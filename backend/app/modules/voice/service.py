import asyncio
from collections.abc import AsyncGenerator, Awaitable, Callable
from contextlib import aclosing, asynccontextmanager
from functools import partial
import os
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from typing import BinaryIO
from uuid import UUID, uuid4

from anyio import CancelScope, move_on_after, to_thread

from app.core.config import settings
from app.core.exceptions import ApplicationError, ConflictError, NotFoundError
from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.model_quota import is_free_tier_exhausted_error, mark_model_quota_exhausted, record_model_quota_usage
from app.infra.object_storage import get_object_storage, is_minio_uri, make_voice_object_key
from app.infra.speech import (
    BUILTIN_EDGE_VOICES,
    LOCAL_ASR_SENSEVOICE_ID,
    LOCAL_ASR_SENSEVOICE_LABEL,
    LOCAL_GPTSOVITS_TTS_MODEL_ID,
    LOCAL_OFFLINE_TTS_HUAYAN_ID,
    LOCAL_OFFLINE_TTS_HUAYAN_LABEL,
    LOCAL_OFFLINE_TTS_PREVIEW,
    MAX_TTS_TEXT_CHARS,
    VOICE_PACKAGE_REGISTRY,
    DashScopeSpeech,
    EdgeTtsAdapter,
    GptSovitsTtsAdapter,
    SherpaOnnxTtsAdapter,
    SpeechInputError,
    SpeechProviderError,
    TtsAdapter,
    TtsFallbackChain,
    TtsRequest,
    extract_voice_zip,
    get_builtin_edge_voice,
    get_tts_spec,
    is_gptsovits_dir_ready,
    is_offline_tts_ready,
    is_self_owned_voice,
    remove_onnx_voice_dir,
    synthesize_edge_tts,
    synthesize_local_onnx_wav,
    transcribe_local_sensevoice,
    write_onnx_voice_zip,
)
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
    return VoiceProfileItem(
        id=profile.id,
        model_id=profile.model_id,
        name=profile.name,
        status=profile.status,
        is_local=is_self_owned_voice(profile.model_id),
    )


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


def _legacy_local_voice_dir(user_id: int, voice_id: UUID) -> Path:
    return settings.voice.storage_path / "profiles" / str(user_id) / str(voice_id)


def _cached_voice_dir(user_id: int, voice_id: UUID) -> Path:
    return settings.voice.storage_path / "cache" / str(user_id) / str(voice_id)


def _ensure_voice_tmp_dir() -> Path:
    tmp_dir = settings.voice.tmp_path
    tmp_dir.mkdir(parents=True, exist_ok=True)
    return tmp_dir


def _dir_size_bytes(root: Path) -> int:
    total = 0
    if not root.exists():
        return 0
    for item in root.rglob("*"):
        if item.is_file():
            try:
                total += item.stat().st_size
            except OSError:
                continue
    return total


def _enforce_voice_cache_limit(cache_root: Path, max_bytes: int, *, keep_dir: Path | None = None) -> None:
    """按最近访问时间（mtime）淘汰超出容量上限的音色缓存目录，避免磁盘无限增长。"""
    if not cache_root.is_dir() or max_bytes <= 0:
        return
    keep_resolved = keep_dir.resolve() if keep_dir is not None else None
    entries: list[tuple[float, int, Path]] = []
    total = 0
    for user_dir in cache_root.iterdir():
        if not user_dir.is_dir():
            continue
        for voice_dir in user_dir.iterdir():
            if not voice_dir.is_dir():
                continue
            size = _dir_size_bytes(voice_dir)
            total += size
            try:
                mtime = voice_dir.stat().st_mtime
            except OSError:
                mtime = 0.0
            entries.append((mtime, size, voice_dir))
    if total <= max_bytes:
        return
    entries.sort(key=lambda item: item[0])
    for _, size, voice_dir in entries:
        if total <= max_bytes:
            break
        if keep_resolved is not None and voice_dir.resolve() == keep_resolved:
            continue
        remove_onnx_voice_dir(voice_dir)
        total -= size
        logger.info("已按 LRU 淘汰过期音色缓存", voice_dir=str(voice_dir), freed_bytes=size)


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
        system_voices: list[VoiceModelOption] = [
            *(VoiceModelOption(id=v.id, label=v.label, is_free=True) for v in BUILTIN_EDGE_VOICES),
            VoiceModelOption(id=LOCAL_OFFLINE_TTS_HUAYAN_ID, label=LOCAL_OFFLINE_TTS_HUAYAN_LABEL, is_free=True),
        ]
        for model in tts_models:
            spec = get_tts_spec(model.upstream_name)
            if spec is None:
                continue
            options = system_voices if spec.system_preview is not None else enrollment_models
            options.append(_voice_model_option(model))

        builtin_asr = VoiceModelOption(
            id=LOCAL_ASR_SENSEVOICE_ID,
            label=LOCAL_ASR_SENSEVOICE_LABEL,
            is_free=True,
        )
        return VoiceConfig(
            asr_models=[builtin_asr, *(_voice_model_option(model) for model in asr_models)],
            tts_models=enrollment_models,
            voices=[_voice_item(profile) for profile in profiles],
            system_voices=system_voices,
        )

    async def _refresh_pending(self, user_id: int, profiles: list[VoiceProfile]) -> None:
        refreshed: dict[UUID, VoiceStatus] = {}
        for profile in profiles:
            if profile.status != "pending" or is_self_owned_voice(profile.model_id):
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
        if model_id == LOCAL_ASR_SENSEVOICE_ID:
            try:
                text = await transcribe_local_sensevoice(
                    settings.voice.sensevoice_path,
                    audio,
                    num_threads=settings.voice.num_threads,
                )
            except SpeechProviderError as exc:
                raise speech_error(exc) from exc
            return Transcription(text=text)

        model = await self._resolve_model(user_id, model_id, "asr")
        try:
            text = await _provider(model).transcribe(model.upstream_name, audio)
        except SpeechProviderError as exc:
            if is_free_tier_exhausted_error(exc):
                await mark_model_quota_exhausted(user_id=user_id, model_ref=model.id)
            raise speech_error(exc) from exc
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

    async def import_onnx_voice(self, user_id: int, name: str, archive: bytes | BinaryIO) -> VoiceProfileItem:
        """通过音色包注册表自动识别引擎（ONNX / GPT-SoVITS / 后续扩展）并安全校验后持久化存入 MinIO。"""
        name = name.strip()
        if not name:
            raise ApplicationError("请输入音色名称", status_code=422, code="INVALID_VOICE_NAME")
        try:
            detected = await to_thread.run_sync(VOICE_PACKAGE_REGISTRY.inspect_and_validate, archive)
        except SpeechProviderError as exc:
            raise speech_error(exc) from exc

        voice_id = uuid4()
        storage = get_object_storage()
        object_key = make_voice_object_key(user_id, voice_id, ".zip")
        bucket = settings.minio.voice_bucket
        if isinstance(archive, bytes):
            minio_uri = await storage.put_bytes(object_key, archive, content_type="application/zip", bucket=bucket)
        else:
            minio_uri = await storage.put_stream(object_key, archive, content_type="application/zip", bucket=bucket)

        with CancelScope(shield=True):
            try:
                async with open_session() as session:
                    profile = await VoiceProfileRepository(session).add(
                        user_id,
                        detected.model_id,
                        name,
                        minio_uri,
                        status="ready",
                        voice_id=voice_id,
                    )
                    await session.commit()
            except Exception:
                await storage.delete_object(minio_uri)
                raise
        logger.info(
            "用户导入自有音色包至 MinIO",
            user_id=user_id,
            voice_id=str(voice_id),
            engine=detected.engine_label,
            model_id=detected.model_id,
            name=name,
        )
        return _voice_item(profile)

    @asynccontextmanager
    async def open_onnx_voice_download(self, user_id: int, voice_id: UUID) -> AsyncGenerator[tuple[str, Path], None]:
        """在响应发送期间保留授权用户的音色 ZIP 文件。"""
        async with open_session() as session:
            profile = await VoiceProfileRepository(session).get_owned(user_id, voice_id)
        if profile is None:
            raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
        if not is_self_owned_voice(profile.model_id):
            raise ApplicationError("仅自有导入的音色支持导出模型文件", status_code=422, code="VOICE_NOT_LOCAL")

        safe_name = re.sub(r'[\\/:*?"<>|]+', "_", profile.name).strip() or str(voice_id)
        filename = f"{safe_name}.zip"
        tmp_root = await to_thread.run_sync(_ensure_voice_tmp_dir)
        if is_minio_uri(profile.upstream_voice_id):
            try:
                async with get_object_storage().open_local_copy(
                    profile.upstream_voice_id, temp_dir=tmp_root,
                ) as archive:
                    yield filename, archive
            except FileNotFoundError as exc:
                raise ApplicationError("音色模型包在对象存储中已丢失", status_code=502, code="SPEECH_UPSTREAM_ERROR") from exc
            return

        with TemporaryDirectory(prefix="voice_export_", dir=str(tmp_root)) as directory:
            archive = Path(directory) / "voice.zip"
            try:
                await to_thread.run_sync(write_onnx_voice_zip, _legacy_local_voice_dir(user_id, voice_id), archive)
            except SpeechProviderError as exc:
                raise speech_error(exc) from exc
            yield filename, archive

    async def _ensure_voice_runtime_dir(self, user_id: int, profile: VoiceProfile) -> Path:
        """为本地或同机推理引擎准备可重建缓存目录；MinIO 音色按需安全解压，历史本地音色直接返回原目录。"""
        if not is_minio_uri(profile.upstream_voice_id):
            return _legacy_local_voice_dir(user_id, profile.id)

        cache_dir = _cached_voice_dir(user_id, profile.id)
        ready = (
            is_gptsovits_dir_ready(cache_dir)
            if profile.model_id == LOCAL_GPTSOVITS_TTS_MODEL_ID
            else is_offline_tts_ready(cache_dir)
        )
        if ready:
            try:
                os.utime(cache_dir, None)
            except OSError:
                pass
            return cache_dir

        handler = VOICE_PACKAGE_REGISTRY.get(profile.model_id)
        tmp_root = await to_thread.run_sync(_ensure_voice_tmp_dir)
        try:
            async with get_object_storage().open_local_copy(
                profile.upstream_voice_id, temp_dir=tmp_root,
            ) as archive:
                await to_thread.run_sync(partial(
                    extract_voice_zip,
                    archive,
                    cache_dir,
                    max_uncompressed_bytes=handler.max_uncompressed_bytes if handler else 512 * 1024 * 1024,
                    max_single_file_bytes=handler.max_single_file_bytes if handler else 300 * 1024 * 1024,
                    max_files=handler.max_files if handler else 2000,
                ))
            await to_thread.run_sync(
                partial(
                    _enforce_voice_cache_limit,
                    settings.voice.storage_path / "cache",
                    settings.voice.cache_max_bytes,
                    keep_dir=cache_dir,
                )
            )
        except FileNotFoundError as exc:
            raise ApplicationError("音色模型包已丢失，请重新导入", status_code=502, code="SPEECH_UPSTREAM_ERROR") from exc
        except SpeechProviderError as exc:
            raise speech_error(exc) from exc
        return cache_dir

    async def _cleanup_local_voice_artifacts(self, user_id: int, voice_id: UUID, upstream_voice_id: str | None) -> None:
        if upstream_voice_id and is_minio_uri(upstream_voice_id):
            await get_object_storage().delete_object(upstream_voice_id)
        await asyncio.to_thread(remove_onnx_voice_dir, _cached_voice_dir(user_id, voice_id))
        await asyncio.to_thread(remove_onnx_voice_dir, _legacy_local_voice_dir(user_id, voice_id))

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
        upstream_ref: str | None = None
        if not local_only:
            async with open_session() as session:
                owned = await VoiceProfileRepository(session).get_owned(user_id, voice_id)
            if owned is None:
                raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
            upstream_ref = owned.upstream_voice_id
            if is_self_owned_voice(owned.model_id):
                with CancelScope(shield=True):
                    async with open_session() as session:
                        await VoiceProfileRepository(session).delete(user_id, voice_id)
                        await session.commit()
                    await self._cleanup_local_voice_artifacts(user_id, voice_id, upstream_ref)
                logger.info("用户删除自有音色模型", user_id=user_id, voice_id=str(voice_id), model_id=owned.model_id)
                return VoiceDeleteResponse(remote_deleted=True)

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
                owned = await VoiceProfileRepository(session).get_owned(user_id, voice_id)
                upstream_ref = owned.upstream_voice_id if owned is not None else upstream_ref
                removed = await VoiceProfileRepository(session).delete(user_id, voice_id)
                if local_only and not removed:
                    raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
                await session.commit()
            await self._cleanup_local_voice_artifacts(user_id, voice_id, upstream_ref)
        if local_only:
            logger.info("用户移除本地音色记录", user_id=user_id, voice_id=str(voice_id))
        return VoiceDeleteResponse(remote_deleted=not local_only)

    async def preview(self, user_id: int, payload: PlaybackRequest) -> tuple[AsyncGenerator[bytes, None], str]:
        custom_text = payload.text.strip() if payload.text and payload.text.strip() else None
        return await self._prepare_synthesis(user_id, payload, custom_text, speed=payload.speed)

    async def synthesize(self, user_id: int, payload: SynthesizeRequest) -> tuple[AsyncGenerator[bytes, None], str]:
        await ChatThreadService().require_owned(user_id, payload.thread_id)
        content = await self.read_completed_reply(payload.thread_id, payload.message_id)
        if not content:
            raise NotFoundError("这条消息没有已完成的助手回复", code="VOICE_REPLY_NOT_FOUND")
        return await self._prepare_synthesis(user_id, payload, _spoken_text(content), speed=payload.speed)

    async def _run_tts_chain(
        self,
        chain: TtsFallbackChain,
        request: TtsRequest,
    ) -> tuple[AsyncGenerator[bytes, None], str]:
        try:
            result = await chain.synthesize(request)
        except SpeechProviderError as exc:
            raise speech_error(exc) from exc
        return self._wrap_local_stream(result.stream), result.media_type

    async def _prepare_synthesis(
        self,
        user_id: int,
        target: PlaybackRequest,
        text: str | None = None,
        *,
        speed: float = 1.0,
    ) -> tuple[AsyncGenerator[bytes, None], str]:
        if target.system_model_id is not None:
            if target.system_model_id == LOCAL_OFFLINE_TTS_HUAYAN_ID:
                spoken = text if text is not None else LOCAL_OFFLINE_TTS_PREVIEW
                adapter = SherpaOnnxTtsAdapter(
                    settings.voice.offline_tts_path,
                    num_threads=settings.voice.num_threads,
                    is_builtin_huayan=True,
                    synthesizer=synthesize_local_onnx_wav,
                )
                return self._wrap_local_stream(adapter.synthesize(TtsRequest(text=spoken, speed=speed))), adapter.media_type

            builtin_edge = get_builtin_edge_voice(target.system_model_id)
            if builtin_edge is not None:
                spoken = text if text is not None else builtin_edge.preview_text
                chain = TtsFallbackChain([
                    EdgeTtsAdapter(builtin_edge.voice_name, synthesizer=synthesize_edge_tts),
                    SherpaOnnxTtsAdapter(
                        settings.voice.offline_tts_path,
                        num_threads=settings.voice.num_threads,
                        is_builtin_huayan=True,
                        synthesizer=synthesize_local_onnx_wav,
                    ),
                ])
                return await self._run_tts_chain(chain, TtsRequest(text=spoken, speed=speed))

        if target.voice_id is not None:
            async with open_session() as session:
                owned = await VoiceProfileRepository(session).get_owned(user_id, target.voice_id)
            if owned is None:
                raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
            if owned.status != "ready":
                raise ConflictError("这个音色尚未就绪", code="VOICE_NOT_READY")
            if is_self_owned_voice(owned.model_id):
                spoken = text if text is not None else _PREVIEW_TEXT
                runtime_dir = await self._ensure_voice_runtime_dir(user_id, owned)
                if owned.model_id == LOCAL_GPTSOVITS_TTS_MODEL_ID:
                    adapters: list[TtsAdapter] = [
                        GptSovitsTtsAdapter(
                            base_url=endpoint,
                            voice_dir=runtime_dir,
                            api_token=settings.voice.gptsovits_api_token,
                            connect_timeout=settings.voice.gptsovits_connect_timeout,
                            read_timeout=settings.voice.gptsovits_read_timeout,
                        )
                        for endpoint in settings.voice.gptsovits_endpoints
                    ]
                    adapters.append(EdgeTtsAdapter(BUILTIN_EDGE_VOICES[0].voice_name, synthesizer=synthesize_edge_tts))
                    adapters.append(
                        SherpaOnnxTtsAdapter(
                            settings.voice.offline_tts_path,
                            num_threads=settings.voice.num_threads,
                            is_builtin_huayan=True,
                            synthesizer=synthesize_local_onnx_wav,
                        )
                    )
                    return await self._run_tts_chain(TtsFallbackChain(adapters), TtsRequest(text=spoken, speed=speed))

                adapter = SherpaOnnxTtsAdapter(
                    runtime_dir,
                    num_threads=settings.voice.num_threads,
                    synthesizer=synthesize_local_onnx_wav,
                )
                return self._wrap_local_stream(adapter.synthesize(TtsRequest(text=spoken, speed=speed))), adapter.media_type

        return self._synthesize_dashscope(user_id, target, text, speed=speed), "audio/mpeg"

    @staticmethod
    async def _wrap_local_stream(stream: AsyncGenerator[bytes, None]) -> AsyncGenerator[bytes, None]:
        try:
            async with aclosing(stream):
                async for chunk in stream:
                    yield chunk
        except SpeechProviderError as exc:
            raise speech_error(exc) from exc

    async def _synthesize_dashscope(
        self, user_id: int, target: PlaybackRequest, text: str | None = None, *, speed: float = 1.0,
    ) -> AsyncGenerator[bytes, None]:
        if target.voice_id is not None:
            profile, model = await self._voice_model(user_id, target.voice_id, for_playback=True)
            upstream_voice = profile.upstream_voice_id
            preview = _PREVIEW_TEXT
        else:
            assert target.system_model_id is not None
            model = await self._resolve_model(user_id, target.system_model_id, "tts")
            spec = get_tts_spec(model.upstream_name)
            if spec is None or spec.system_preview is None:
                raise ApplicationError("请选择可用的系统音色", status_code=422, code="INVALID_SPEECH_MODEL")
            upstream_voice = None
            preview = spec.system_preview
        spoken = text if text is not None else preview
        try:
            stream = _provider(model).synthesize(model.upstream_name, upstream_voice, spoken, speed=speed)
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
