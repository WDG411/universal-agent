"""语音领域应用服务：编排语音配置、本地/云端转写、音色管理与多引擎流式语音合成。"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from contextlib import aclosing, asynccontextmanager
from pathlib import Path
from typing import BinaryIO
from uuid import UUID, uuid4

from anyio import CancelScope, move_on_after

from app.core.config import settings
from app.core.exceptions import ApplicationError, ConflictError, NotFoundError
from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.model_quota import is_free_tier_exhausted_error, mark_model_quota_exhausted, record_model_quota_usage
from app.infra.mq import ROUTING_RESOURCE_CLEANUP_REQUESTED, enqueue_outbox_event
from app.infra.object_storage import get_object_storage, is_minio_uri
from app.infra.speech import (
    BUILTIN_EDGE_VOICES,
    BUILTIN_LOCAL_TTS_VOICES,
    LOCAL_ASR_QWEN3_ID,
    LOCAL_ASR_QWEN3_LABEL,
    LOCAL_ASR_SENSEVOICE_ID,
    LOCAL_ASR_SENSEVOICE_LABEL,
    LOCAL_ASR_STREAMING_ZIPFORMER_ID,
    LOCAL_ASR_STREAMING_ZIPFORMER_LABEL,
    LOCAL_GPTSOVITS_TTS_MODEL_ID,
    LOCAL_ONNX_TTS_MODEL_ID,
    AsrAdapter,
    AsrProviderRegistry,
    DashScopeSpeech,
    DashScopeTtsAdapter,
    EdgeTtsAdapter,
    GptSovitsTtsAdapter,
    LocalQwenTtsAdapter,
    SherpaOnnxTtsAdapter,
    SpeechEmptyAudioError,
    SpeechInputError,
    SpeechProviderError,
    TtsAdapter,
    TtsAdapterFactory,
    TtsFallbackChain,
    TtsRequest,
    get_builtin_edge_voice,
    get_builtin_local_tts_voice,
    get_tts_spec,
    is_self_owned_voice,
    synthesize_edge_tts,
    synthesize_local_onnx_wav,
    transcribe_local_qwen_asr,
    is_streaming_zipformer_ready,
    transcribe_local_sensevoice,
    transcribe_streaming_zipformer_wav,
)
from app.modules.models.schemas import SpeechModelKind
from app.modules.models.service import ModelCatalogService, SpeechModelConnection, SpeechModelOption

from .package_store import VoicePackageStore, enforce_voice_cache_limit as _enforce_voice_cache_limit
from .repository import VoiceProfile, VoiceProfileRepository
from .schemas import (
    PlaybackRequest,
    Transcription,
    VoiceConfig,
    VoiceDeleteResponse,
    VoiceModelOption,
    VoiceProfileItem,
    VoiceStatus,
)

logger = get_logger(__name__)
_PREVIEW_TEXT = "你好，我是你的 AI 助手。你可以直接跟我说话，我会用这个音色回答。"
_PENDING_STATUS_TIMEOUT_SECONDS = 5.0

__all__ = ["VoiceService", "_enforce_voice_cache_limit", "speech_error"]


def speech_error(error: SpeechProviderError) -> ApplicationError:
    if isinstance(error, SpeechInputError):
        return ApplicationError(str(error), status_code=422, code="INVALID_SPEECH_INPUT")
    if isinstance(error, SpeechEmptyAudioError):
        return ApplicationError(str(error), status_code=502, code="VOICE_EMPTY_AUDIO")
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


class _ConfiguredLocalQwenAsrAdapter:
    """将动态配置的 LOCAL_ASR_URL 包装为符合 AsrAdapter 协议的适配器。"""

    @property
    def name(self) -> str:
        return LOCAL_ASR_QWEN3_ID

    def is_available(self) -> bool:
        return bool(settings.voice.normalized_local_asr_url)

    async def transcribe(self, audio: bytes, *, language: str | None = None) -> str:
        del language
        base_url = settings.voice.normalized_local_asr_url
        if not base_url:
            raise ApplicationError(
                "当前节点未配置本地 GPU ASR 服务地址（LOCAL_ASR_URL）",
                status_code=503,
                code="VOICE_ENDPOINT_UNCONFIGURED",
            )
        return await transcribe_local_qwen_asr(
            base_url,
            audio,
            api_token=settings.app_secret,
            connect_timeout=settings.voice.local_asr_connect_timeout,
            read_timeout=settings.voice.local_asr_read_timeout,
        )


class _ConfiguredSenseVoiceAsrAdapter:
    """将本地 SenseVoiceSmall CPU 识别封装为符合 AsrAdapter 协议的适配器。"""

    @property
    def name(self) -> str:
        return LOCAL_ASR_SENSEVOICE_ID

    def is_available(self) -> bool:
        return True

    async def transcribe(self, audio: bytes, *, language: str | None = None) -> str:
        del language
        return await transcribe_local_sensevoice(
            settings.voice.sensevoice_path,
            audio,
            num_threads=settings.voice.num_threads,
        )


class _ConfiguredStreamingZipformerAsrAdapter:
    """将本地 CPU 流式 Zipformer 识别封装为符合 AsrAdapter 协议的适配器。"""

    @property
    def name(self) -> str:
        return LOCAL_ASR_STREAMING_ZIPFORMER_ID

    def is_available(self) -> bool:
        return is_streaming_zipformer_ready(settings.voice.streaming_asr_path)

    async def transcribe(self, audio: bytes, *, language: str | None = None) -> str:
        del language
        return await transcribe_streaming_zipformer_wav(
            settings.voice.streaming_asr_path,
            audio,
            num_threads=settings.voice.num_threads,
        )


def _build_default_asr_registry() -> AsrProviderRegistry:
    registry = AsrProviderRegistry()
    registry.register(LOCAL_ASR_STREAMING_ZIPFORMER_ID, _ConfiguredStreamingZipformerAsrAdapter)
    registry.register(LOCAL_ASR_QWEN3_ID, _ConfiguredLocalQwenAsrAdapter)
    registry.register(LOCAL_ASR_SENSEVOICE_ID, _ConfiguredSenseVoiceAsrAdapter)
    return registry


def _build_local_qwen_tts_plan(system_model_id: str, text: str | None) -> tuple[list[TtsAdapter], str]:
    builtin = get_builtin_local_tts_voice(system_model_id)
    if builtin is None:
        raise ValueError(f"未找到内置本地 GPU 音色定义：{system_model_id}")
    base_url = settings.voice.normalized_local_tts_url
    if not base_url:
        raise ApplicationError(
            "当前节点未配置本地 GPU TTS 服务地址（LOCAL_TTS_URL）",
            status_code=503,
            code="VOICE_ENDPOINT_UNCONFIGURED",
        )
    spoken = text if text is not None else builtin.preview_text
    return [
        LocalQwenTtsAdapter(
            base_url=base_url,
            speaker=builtin.speaker,
            language=builtin.language,
            instruct=builtin.instruct,
            api_token=settings.app_secret,
            connect_timeout=settings.voice.local_tts_connect_timeout,
            read_timeout=settings.voice.local_tts_read_timeout,
        )
    ], spoken


def _build_edge_tts_plan(system_model_id: str, text: str | None) -> tuple[list[TtsAdapter], str]:
    builtin = get_builtin_edge_voice(system_model_id)
    if builtin is None:
        raise ValueError(f"未找到内置 Edge 音色定义：{system_model_id}")
    spoken = text if text is not None else builtin.preview_text
    return [EdgeTtsAdapter(builtin.voice_name, synthesizer=synthesize_edge_tts)], spoken


def _build_gptsovits_tts_plan(runtime_dir: Path, text: str | None) -> tuple[list[TtsAdapter], str]:
    if not settings.voice.gptsovits_endpoints:
        raise ApplicationError(
            "未配置 GPT-SoVITS 推理服务地址，请先在服务端配置 VOICE_GPTSOVITS_ENDPOINTS",
            status_code=503,
            code="VOICE_ENDPOINT_UNCONFIGURED",
        )
    spoken = text if text is not None else _PREVIEW_TEXT
    adapters: list[TtsAdapter] = [
        GptSovitsTtsAdapter(
            base_url=endpoint,
            voice_dir=runtime_dir,
            api_token=settings.app_secret,
            connect_timeout=settings.voice.gptsovits_connect_timeout,
            read_timeout=settings.voice.gptsovits_read_timeout,
            streaming_mode=settings.voice.gptsovits_streaming_mode,
        )
        for endpoint in settings.voice.gptsovits_endpoints
    ]
    return adapters, spoken


def _build_sherpa_onnx_tts_plan(runtime_dir: Path, text: str | None) -> tuple[list[TtsAdapter], str]:
    spoken = text if text is not None else _PREVIEW_TEXT
    return [
        SherpaOnnxTtsAdapter(
            runtime_dir,
            num_threads=settings.voice.num_threads,
            synthesizer=synthesize_local_onnx_wav,
        )
    ], spoken


def _build_default_tts_factory() -> TtsAdapterFactory:
    factory = TtsAdapterFactory()
    factory.register_system_voice(
        "local-qwen3-tts",
        lambda model_id: get_builtin_local_tts_voice(model_id) is not None,
        _build_local_qwen_tts_plan,
    )
    factory.register_system_voice(
        "local-edge-tts",
        lambda model_id: get_builtin_edge_voice(model_id) is not None,
        _build_edge_tts_plan,
    )
    factory.register_self_owned(LOCAL_GPTSOVITS_TTS_MODEL_ID, _build_gptsovits_tts_plan)
    factory.register_self_owned(LOCAL_ONNX_TTS_MODEL_ID, _build_sherpa_onnx_tts_plan)
    return factory


class VoiceService:
    def __init__(
        self,
        *,
        package_store: VoicePackageStore | None = None,
        asr_registry: AsrProviderRegistry | None = None,
        tts_factory: TtsAdapterFactory | None = None,
    ) -> None:
        self.package_store = package_store or VoicePackageStore(get_storage=lambda: get_object_storage())
        self.asr_registry = asr_registry or _build_default_asr_registry()
        self.tts_factory = tts_factory or _build_default_tts_factory()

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
        local_gpu_voices = (
            [VoiceModelOption(id=v.id, label=v.label, is_free=True) for v in BUILTIN_LOCAL_TTS_VOICES]
            if settings.voice.normalized_local_tts_url
            else []
        )
        system_voices: list[VoiceModelOption] = [
            *local_gpu_voices,
            *(VoiceModelOption(id=v.id, label=v.label, is_free=True) for v in BUILTIN_EDGE_VOICES),
        ]
        for model in tts_models:
            spec = get_tts_spec(model.upstream_name)
            if spec is None or spec.system_preview is not None:
                continue
            enrollment_models.append(_voice_model_option(model))

        streaming_zipformer_asr = (
            [
                VoiceModelOption(
                    id=LOCAL_ASR_STREAMING_ZIPFORMER_ID,
                    label=LOCAL_ASR_STREAMING_ZIPFORMER_LABEL,
                    is_free=True,
                )
            ]
            if is_streaming_zipformer_ready(settings.voice.streaming_asr_path)
            else []
        )
        local_gpu_asr = (
            [VoiceModelOption(id=LOCAL_ASR_QWEN3_ID, label=LOCAL_ASR_QWEN3_LABEL, is_free=True)]
            if settings.voice.normalized_local_asr_url
            else []
        )
        builtin_asr = VoiceModelOption(
            id=LOCAL_ASR_SENSEVOICE_ID,
            label=LOCAL_ASR_SENSEVOICE_LABEL,
            is_free=True,
        )
        return VoiceConfig(
            asr_models=[
                *local_gpu_asr,
                builtin_asr,
                *streaming_zipformer_asr,
                *(_voice_model_option(model) for model in asr_models),
            ],
            tts_models=enrollment_models,
            voices=[_voice_item(profile) for profile in profiles],
            system_voices=system_voices,
        )

    async def _refresh_pending(self, user_id: int, profiles: list[VoiceProfile]) -> None:
        pending_profiles = [
            profile
            for profile in profiles
            if profile.status == "pending" and not is_self_owned_voice(profile.model_id)
        ]
        if not pending_profiles:
            return

        # 一次性批量预加载所有待探测音色关联的 TTS 模型连接凭证，消除 N+1 数据库查询
        unique_model_ids = {profile.model_id for profile in pending_profiles}
        models_by_id: dict[str, SpeechModelConnection] = {}
        async with open_session() as session:
            catalog = ModelCatalogService(session)
            batch_resolver = getattr(catalog, "resolve_speech_models", None)
            if callable(batch_resolver):
                models_by_id = await batch_resolver(
                    user_id, unique_model_ids, "tts", require_enabled=False,
                )
            else:
                for model_id in unique_model_ids:
                    try:
                        models_by_id[model_id] = await catalog.resolve_speech_model(
                            user_id, model_id, "tts", require_enabled=False,
                        )
                    except ApplicationError:
                        continue

        async def _probe_one(profile: VoiceProfile) -> tuple[UUID, VoiceStatus] | None:
            model = models_by_id.get(profile.model_id)
            if model is None:
                logger.warning(
                    "暂时无法查询音色状态（关联语音模型不可用）",
                    voice_id=str(profile.id),
                    model_id=profile.model_id,
                )
                return None
            try:
                status = await asyncio.wait_for(
                    _provider(model).voice_status(profile.upstream_voice_id),
                    timeout=_PENDING_STATUS_TIMEOUT_SECONDS,
                )
            except TimeoutError:
                logger.warning(
                    "查询音色状态超时，保留原 pending 状态",
                    voice_id=str(profile.id),
                    timeout_seconds=_PENDING_STATUS_TIMEOUT_SECONDS,
                )
                return None
            except (ApplicationError, SpeechProviderError) as exc:
                logger.warning("暂时无法查询音色状态", voice_id=str(profile.id), reason=str(exc))
                return None
            if status != "pending":
                return (profile.id, status)
            return None

        results = await asyncio.gather(*(_probe_one(profile) for profile in pending_profiles))
        refreshed: dict[UUID, VoiceStatus] = {
            voice_id: status
            for item in results
            if item is not None
            for voice_id, status in (item,)
        }

        if refreshed:
            async with open_session() as session:
                repo = VoiceProfileRepository(session)
                for voice_id, status in refreshed.items():
                    await repo.finish_enrollment(user_id, voice_id, status)
                await session.commit()
                profiles[:] = await repo.list_owned(user_id)

    async def transcribe(self, user_id: int, model_id: str, audio: bytes) -> Transcription:
        local_adapter: AsrAdapter | None = self.asr_registry.resolve(model_id)
        if local_adapter is not None:
            try:
                text = await local_adapter.transcribe(audio)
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

        voice_id = uuid4()
        detected, minio_uri = await self.package_store.import_archive(user_id, voice_id, archive)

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
                await get_object_storage().delete_object(minio_uri)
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

        async with self.package_store.open_download(user_id, profile) as download:
            yield download

    async def _voice_model(
        self,
        user_id: int,
        voice_id: UUID,
        *,
        for_playback: bool,
        lock_catalog: bool = True,
    ) -> tuple[VoiceProfile, SpeechModelConnection]:
        async with open_session() as session:
            catalog = ModelCatalogService(session)
            if lock_catalog:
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
                queued_remote_cleanup = bool(
                    settings.rabbitmq.enabled and upstream_ref and is_minio_uri(upstream_ref)
                )
                with CancelScope(shield=True):
                    async with open_session() as session:
                        await VoiceProfileRepository(session).delete(user_id, voice_id)
                        if queued_remote_cleanup and upstream_ref:
                            await enqueue_outbox_event(
                                session,
                                event_key=f"resource.cleanup:voice:{voice_id}",
                                routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
                                payload={
                                    "resource": "voice",
                                    "user_id": user_id,
                                    "voice_id": str(voice_id),
                                    "minio_uris": [upstream_ref],
                                },
                            )
                        await session.commit()
                    await self.package_store.cleanup(
                        user_id, voice_id, None if queued_remote_cleanup else upstream_ref,
                    )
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
                    status_code=502, code="VOICE_REMOTE_DELETE_FAILED", detail={"reason": type(exc).__name__},
                ) from exc
        with CancelScope(shield=True):
            async with open_session() as session:
                owned = await VoiceProfileRepository(session).get_owned(user_id, voice_id)
                upstream_ref = owned.upstream_voice_id if owned is not None else upstream_ref
                removed = await VoiceProfileRepository(session).delete(user_id, voice_id)
                if local_only and not removed:
                    raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
                queued_remote_cleanup = bool(
                    settings.rabbitmq.enabled and upstream_ref and is_minio_uri(upstream_ref)
                )
                if queued_remote_cleanup and upstream_ref:
                    await enqueue_outbox_event(
                        session,
                        event_key=f"resource.cleanup:voice:{voice_id}",
                        routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
                        payload={
                            "resource": "voice",
                            "user_id": user_id,
                            "voice_id": str(voice_id),
                            "minio_uris": [upstream_ref],
                        },
                    )
                await session.commit()
            await self.package_store.cleanup(
                user_id, voice_id, None if queued_remote_cleanup else upstream_ref,
            )
        if local_only:
            logger.info("用户移除本地音色记录", user_id=user_id, voice_id=str(voice_id))
        return VoiceDeleteResponse(remote_deleted=not local_only)

    async def prewarm_voice(self, user_id: int, voice_id: UUID) -> None:
        """在房间建连期后台预热自有 GPT-SoVITS 权重，消除首轮首包加载延迟。"""
        async with open_session() as session:
            owned = await VoiceProfileRepository(session).get_owned(user_id, voice_id)
        if owned is None or owned.status != "ready" or not is_self_owned_voice(owned.model_id):
            return
        runtime_dir = await self.package_store.ensure_runtime_dir(user_id, owned)
        resolved = self.tts_factory.resolve_self_owned(owned.model_id, runtime_dir, None)
        if resolved is None:
            return
        adapters, _ = resolved
        for adapter in adapters:
            if isinstance(adapter, GptSovitsTtsAdapter) and adapter.is_available():
                await adapter.prewarm()
                return

    async def preview(self, user_id: int, payload: PlaybackRequest) -> tuple[AsyncGenerator[bytes, None], str]:
        custom_text = payload.text.strip() if payload.text and payload.text.strip() else None
        return await self._prepare_synthesis(user_id, payload, custom_text, speed=payload.speed)

    async def _run_tts_chain(
        self,
        chain: TtsFallbackChain,
        request: TtsRequest,
    ) -> tuple[AsyncGenerator[bytes, None], str]:
        try:
            result = await chain.synthesize(request)
        except SpeechProviderError as exc:
            raise speech_error(exc) from exc
        return self._wrap_tts_stream(result.stream), result.media_type

    async def _resolve_tts_plan(
        self,
        user_id: int,
        target: PlaybackRequest,
        text: str | None,
    ) -> tuple[list[TtsAdapter], str]:
        """解析目标音色对应的 TtsAdapter 策略列表与实际播报文本，不做跨音色静默降级。"""
        if target.system_model_id is not None:
            resolved_system = self.tts_factory.resolve_system_voice(target.system_model_id, text)
            if resolved_system is not None:
                return resolved_system

        if target.voice_id is not None:
            async with open_session() as session:
                owned = await VoiceProfileRepository(session).get_owned(user_id, target.voice_id)
            if owned is None:
                raise NotFoundError("音色不存在", code="VOICE_NOT_FOUND")
            if owned.status != "ready":
                raise ConflictError("这个音色尚未就绪", code="VOICE_NOT_READY")
            if is_self_owned_voice(owned.model_id):
                runtime_dir = await self.package_store.ensure_runtime_dir(user_id, owned)
                resolved_self = self.tts_factory.resolve_self_owned(owned.model_id, runtime_dir, text)
                if resolved_self is None:
                    raise ApplicationError("暂不支持该自有音色推理引擎", status_code=422, code="UNSUPPORTED_VOICE_ENGINE")
                return resolved_self

            profile, model = await self._voice_model(user_id, target.voice_id, for_playback=True)
            upstream_voice: str | None = profile.upstream_voice_id
            preview = _PREVIEW_TEXT
        else:
            if target.system_model_id is None:
                raise ApplicationError("请指定可用的系统音色", status_code=422, code="INVALID_SPEECH_MODEL")
            model = await self._resolve_model(user_id, target.system_model_id, "tts")
            spec = get_tts_spec(model.upstream_name)
            if spec is None or spec.system_preview is None:
                raise ApplicationError("请选择可用的系统音色", status_code=422, code="INVALID_SPEECH_MODEL")
            upstream_voice = None
            preview = spec.system_preview

        spoken = text if text is not None else preview

        async def _on_dashscope_error(exc: SpeechProviderError) -> None:
            if is_free_tier_exhausted_error(exc):
                await mark_model_quota_exhausted(user_id=user_id, model_ref=model.id)

        async def _on_dashscope_complete(char_count: int) -> None:
            await record_model_quota_usage(user_id=user_id, model_ref=model.id, amount=char_count)

        dashscope_adapter = DashScopeTtsAdapter(
            _provider(model),
            model=model.upstream_name,
            voice=upstream_voice,
            on_error=_on_dashscope_error,
            on_complete=_on_dashscope_complete,
        )
        return [dashscope_adapter], spoken

    async def _prepare_synthesis(
        self,
        user_id: int,
        target: PlaybackRequest,
        text: str | None = None,
        *,
        speed: float = 1.0,
    ) -> tuple[AsyncGenerator[bytes, None], str]:
        adapters, spoken = await self._resolve_tts_plan(user_id, target, text)
        return await self._run_tts_chain(TtsFallbackChain(adapters), TtsRequest(text=spoken, speed=speed))

    @staticmethod
    async def _wrap_tts_stream(stream: AsyncGenerator[bytes, None]) -> AsyncGenerator[bytes, None]:
        try:
            async with aclosing(stream):
                async for chunk in stream:
                    yield chunk
        except SpeechProviderError as exc:
            raise speech_error(exc) from exc
