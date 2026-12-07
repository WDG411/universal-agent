from collections.abc import AsyncGenerator, Awaitable, Callable
from contextlib import aclosing
import re
from uuid import UUID

from anyio import CancelScope, move_on_after

from app.core.exceptions import ApplicationError, ConflictError, NotFoundError
from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.model_quota import is_free_tier_exhausted_error, mark_model_quota_exhausted, record_model_quota_usage
from app.infra.speech import MAX_TTS_TEXT_CHARS, DashScopeSpeech, SpeechInputError, SpeechProviderError, get_tts_spec
from app.modules.conversations.service import ChatThreadService
from app.modules.models.schemas import SpeechModelKind
from app.modules.models.service import ModelCatalogService, SpeechModelConnection, SpeechModelOption

from .repository import VoiceProfile, VoiceProfileRepository
from .schemas import (
    PlaybackRequest, SynthesizeRequest, Transcription, VoiceConfig, VoiceDeleteResponse,
    VoiceModelOption, VoiceProfileItem, VoiceStatus,
)

logger = get_logger(__name__)
_PREVIEW_TEXT = "你好，我是你的 AI 助手。你可以直接跟我说话，我会用这个音色回答。"
_TRUNCATED_NOTICE = "。剩余内容请查看文字回复。"


def speech_error(error: SpeechProviderError) -> ApplicationError:
    if isinstance(error, SpeechInputError):
        return ApplicationError(str(error), status_code=422, code="INVALID_SPEECH_INPUT")
    return ApplicationError(str(error), status_code=502, code="SPEECH_UPSTREAM_ERROR")


def _provider(model: SpeechModelConnection) -> DashScopeSpeech:
    return DashScopeSpeech(base_url=model.base_url, api_key=model.api_key)


def _voice_item(profile: VoiceProfile) -> VoiceProfileItem:
    return VoiceProfileItem(id=profile.id, model_id=profile.model_id, name=profile.name, status=profile.status)


def _voice_model_option(model: SpeechModelOption) -> VoiceModelOption:
    return VoiceModelOption(
        id=model.id,
        label=model.display_name,
        quota_total=model.quota_total,
        quota_used=model.quota_used,
        quota_remaining=model.quota_remaining,
        quota_reset_policy=model.quota_reset_policy,
        quota_expires_at=model.quota_expires_at,
        quota_exhausted=model.quota_exhausted,
    )


def _spoken_text(content: str) -> str:
    content = re.sub(
        r"(?ms)^[ \t]{0,3}(`{3,}|~{3,})[^\n]*\n.*?(?:^[ \t]{0,3}\1[ \t]*$|\Z)",
        "\n代码见文字回复。\n",
        content,
    )
    content = re.sub(r"\[[^\]\n]+\]\(#source-[^)]+\)", "", content)
    content = re.sub(r"!?\[([^\]\n]+)\]\([^)]+\)", r"\1", content)
    content = re.sub(r"(?m)^[ \t]{0,3}(?:#{1,6}[ \t]+|>[ \t]?|[*+-][ \t]+)", "", content)
    text = content.replace("**", "").replace("`", "").strip()
    if not any(character.isalnum() for character in text):
        raise ApplicationError("这条回复没有可朗读的文字", status_code=422, code="VOICE_REPLY_EMPTY")
    if len(text) <= MAX_TTS_TEXT_CHARS:
        return text

    prefix = text[:MAX_TTS_TEXT_CHARS - len(_TRUNCATED_NOTICE)]
    boundary_start = max(0, len(prefix) - 240)
    endings = list(re.finditer(r"[。！？!?；;\n]|\.(?=\s)", prefix[boundary_start:]))
    if endings:
        prefix = prefix[:boundary_start + endings[-1].end()]
    return prefix.rstrip("。！？!?；; .\n\t") + _TRUNCATED_NOTICE


class VoiceService:
    def __init__(self, read_completed_reply: Callable[[UUID, str], Awaitable[str | None]]) -> None:
        self.read_completed_reply = read_completed_reply

    async def _resolve_model(self, user_id: int, model_id: str, kind: SpeechModelKind) -> SpeechModelConnection:
        async with open_session() as session:
            return await ModelCatalogService(session).resolve_speech_model(user_id, model_id, kind)

    async def config(self, user_id: int) -> VoiceConfig:
        async with open_session() as session:
            catalog = ModelCatalogService(session)
            asr_models = await catalog.list_speech_models(user_id, "asr")
            tts_models = await catalog.list_speech_models(user_id, "tts")
            profiles = await VoiceProfileRepository(session).list_owned(user_id)

        await self._refresh_pending(user_id, profiles)
        enrollment_models: list[VoiceModelOption] = []
        system_voices: list[VoiceModelOption] = []
        for model in tts_models:
            spec = get_tts_spec(model.upstream_name)
            if spec is None:
                continue
            options = system_voices if spec.system_preview is not None else enrollment_models
            options.append(_voice_model_option(model))
        return VoiceConfig(
            asr_models=[_voice_model_option(model) for model in asr_models],
            tts_models=enrollment_models,
            voices=[_voice_item(profile) for profile in profiles],
            system_voices=system_voices,
        )

    async def _refresh_pending(self, user_id: int, profiles: list[VoiceProfile]) -> None:
        refreshed: dict[UUID, VoiceStatus] = {}
        for profile in profiles:
            if profile.status != "pending":
                continue
            try:
                current, model = await self._voice_model(user_id, profile.id, for_playback=False)
                status = await _provider(model).voice_status(current.upstream_voice_id)
            except (ApplicationError, SpeechProviderError) as exc:
                logger.warning("暂时无法查询音色状态", voice_id=str(profile.id), reason=str(exc))
                continue
            if status != "pending":
                refreshed[profile.id] = status

        if refreshed:
            async with open_session() as session:
                repo = VoiceProfileRepository(session)
                for voice_id, status in refreshed.items():
                    await repo.finish_enrollment(user_id, voice_id, status)
                await session.commit()
                profiles[:] = await repo.list_owned(user_id)

    async def transcribe(self, user_id: int, model_id: str, audio: bytes) -> Transcription:
        model = await self._resolve_model(user_id, model_id, "asr")
        try:
            text = await _provider(model).transcribe(model.upstream_name, audio)
        except SpeechProviderError as exc:
            if is_free_tier_exhausted_error(exc):
                await mark_model_quota_exhausted(user_id=user_id, model_ref=model.id)
            raise speech_error(exc) from exc
        # 按 16kHz 16-bit 单声道估算音频秒数并记录 ASR 额度消耗。
        estimated_seconds = max(1, round(len(audio) / 32_000))
        await record_model_quota_usage(user_id=user_id, model_ref=model.id, amount=estimated_seconds)
        return Transcription(text=text)

    async def enroll(self, user_id: int, model_id: str, name: str, audio: bytes) -> VoiceProfileItem:
        name = name.strip()
        if not name:
            raise ApplicationError("请输入音色名称", status_code=422, code="INVALID_VOICE_NAME")
        model = await self._resolve_model(user_id, model_id, "tts")
        try:
            provider = _provider(model)
            upstream_id = await provider.enroll(model.upstream_name, audio)
        except SpeechProviderError as exc:
            if is_free_tier_exhausted_error(exc):
                await mark_model_quota_exhausted(user_id=user_id, model_ref=model.id)
            raise speech_error(exc) from exc

        # 远端已经创建音色。提交本地记录，或用原连接清理远端音色。
        with CancelScope(shield=True):
            try:
                async with open_session() as session:
                    current = await ModelCatalogService(session).resolve_speech_model(
                        user_id, model_id, "tts", lock_catalog=True,
                    )
                    if (current.platform_id, current.upstream_name, current.base_url, current.api_key) != (
                        model.platform_id, model.upstream_name, model.base_url, model.api_key,
                    ):
                        raise ConflictError("音色创建期间模型连接已变更，请重试", code="VOICE_MODEL_CHANGED")
                    profile = await VoiceProfileRepository(session).add(user_id, model.id, name, upstream_id)
                    await session.commit()
            except Exception:
                try:
                    with move_on_after(10) as cleanup:
                        await provider.delete_voice(upstream_id)
                    if cleanup.cancel_called:
                        logger.warning("清理未保存音色超时", user_id=user_id, model_id=model_id)
                except SpeechProviderError as exc:
                    logger.warning("清理未保存音色失败", user_id=user_id, model_id=model_id, reason=str(exc))
                raise
        return _voice_item(profile)

    async def _voice_model(
        self, user_id: int, voice_id: UUID, *, for_playback: bool,
    ) -> tuple[VoiceProfile, SpeechModelConnection]:
        async with open_session() as session:
            catalog = ModelCatalogService(session)
            await catalog.lock_for_speech(user_id)
            profile = await VoiceProfileRepository(session).get_owned(user_id, voice_id)
            if profile is None:
                raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
            if for_playback and profile.status != "ready":
                raise ConflictError("这个音色尚未就绪", code="VOICE_NOT_READY")
            model = await catalog.resolve_speech_model(
                user_id, profile.model_id, "tts", require_enabled=for_playback,
            )
        return profile, model

    async def delete(self, user_id: int, voice_id: UUID, *, local_only: bool = False) -> VoiceDeleteResponse:
        if not local_only:
            try:
                profile, model = await self._voice_model(user_id, voice_id, for_playback=False)
                await _provider(model).delete_voice(profile.upstream_voice_id)
            except NotFoundError:
                raise
            except (ApplicationError, SpeechProviderError) as exc:
                raise ApplicationError(
                    "百炼删除结果未确认，可重试或仅移除本地记录",
                    status_code=502, code="VOICE_REMOTE_DELETE_FAILED", detail={"reason": str(exc)},
                ) from exc
        with CancelScope(shield=True):
            async with open_session() as session:
                removed = await VoiceProfileRepository(session).delete(user_id, voice_id)
                if local_only and not removed:
                    raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
                await session.commit()
        if local_only:
            logger.info("用户移除本地音色记录", user_id=user_id, voice_id=str(voice_id))
        return VoiceDeleteResponse(remote_deleted=not local_only)

    def preview(self, user_id: int, payload: PlaybackRequest) -> AsyncGenerator[bytes, None]:
        return self._synthesize(user_id, payload)

    async def synthesize(self, user_id: int, payload: SynthesizeRequest) -> AsyncGenerator[bytes, None]:
        await ChatThreadService().require_owned(user_id, payload.thread_id)
        content = await self.read_completed_reply(payload.thread_id, payload.message_id)
        if not content:
            raise NotFoundError("这条消息没有已完成的助手回复", code="VOICE_REPLY_NOT_FOUND")
        return self._synthesize(user_id, payload, _spoken_text(content))

    async def _synthesize(
        self, user_id: int, target: PlaybackRequest, text: str | None = None,
    ) -> AsyncGenerator[bytes, None]:
        if target.voice_id is not None:
            profile, model = await self._voice_model(user_id, target.voice_id, for_playback=True)
            upstream_voice = profile.upstream_voice_id
            preview = _PREVIEW_TEXT
        else:
            assert target.system_model_id is not None  # PlaybackRequest requires exactly one target.
            model = await self._resolve_model(user_id, target.system_model_id, "tts")
            spec = get_tts_spec(model.upstream_name)
            if spec is None or spec.system_preview is None:
                raise ApplicationError("请选择可用的系统音色", status_code=422, code="INVALID_SPEECH_MODEL")
            upstream_voice = None
            preview = spec.system_preview
        spoken = text if text is not None else preview
        try:
            stream = _provider(model).synthesize(model.upstream_name, upstream_voice, spoken)
            async with aclosing(stream):
                async for chunk in stream:
                    yield chunk
        except SpeechProviderError as exc:
            if is_free_tier_exhausted_error(exc):
                await mark_model_quota_exhausted(user_id=user_id, model_ref=model.id)
            raise speech_error(exc) from exc
        else:
            if spoken:
                await record_model_quota_usage(user_id=user_id, model_ref=model.id, amount=len(spoken))
