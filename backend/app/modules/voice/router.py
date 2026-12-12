from collections.abc import AsyncGenerator
from contextlib import aclosing
from io import SEEK_END
import json
from pathlib import Path
import os
import tempfile
import threading
import zipfile
from typing import Annotated
from urllib.parse import quote
from uuid import UUID

from anyio import move_on_after, to_thread
from fastapi import APIRouter, Depends, File, Form, Request, UploadFile, WebSocket
from fastapi.responses import FileResponse, StreamingResponse
from starlette.background import BackgroundTask

from app.core.config import settings
from app.core.exceptions import ApplicationError, UnauthorizedError
from app.core.logging import get_logger
from app.infra.redis import enforce_rate_limit
from app.infra.speech import MAX_ASR_WAV_BYTES, MAX_ENROLL_WAV_BYTES, is_sensevoice_ready
from app.modules.auth.deps import get_stream_identity, get_stream_user_id
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import guarded_stream
from app.modules.models.schemas import ModelId
from app.modules.runs.router import get_chat_service

from .barge_in import evaluate_barge_in
from .schemas import (
    VOICE_SPEED_MAX, VOICE_SPEED_MIN, BargeInResponse, PlaybackRequest, Transcription, VoiceConfig, VoiceDeleteRequest,
    VoiceDeleteResponse, VoiceProfileItem, WebRtcSessionRequest, WebRtcSessionResponse, WebRtcStatusResponse,
)
from .chat_stream import stream_voice_chat_sse
from .service import VoiceService
from .webrtc_session import get_livekit_session_manager
from .ws_stream import handle_voice_websocket

router = APIRouter(prefix="/api/voice", tags=["语音对话"])
logger = get_logger(__name__)


def _get_service(request: Request) -> VoiceService:
    return request.app.state.voice


Service = Annotated[VoiceService, Depends(_get_service)]
UserId = Annotated[int, Depends(get_stream_user_id)]
Identity = Annotated[AccessIdentity, Depends(get_stream_identity)]
ModelForm = Annotated[ModelId, Form()]
AudioFile = Annotated[UploadFile, File()]


async def _read_upload(file: UploadFile, limit: int, *, too_large_message: str) -> bytes:
    try:
        if file.size is None or file.size <= limit:
            data = await file.read(limit + 1)
            if len(data) <= limit:
                return data
        raise ApplicationError(too_large_message, status_code=413, code="VOICE_AUDIO_TOO_LARGE")
    finally:
        await file.close()


async def _limit(operation: str, user_id: int) -> None:
    await enforce_rate_limit(f"voice-{operation}", str(user_id), settings.redis.runs_per_minute)


async def _audio_response(
    request: Request,
    identity: AccessIdentity,
    source: AsyncGenerator[bytes, None],
    *,
    media_type: str = "audio/mpeg",
) -> StreamingResponse:
    revoked = False

    def on_revoked() -> None:
        nonlocal revoked
        revoked = True

    stream = guarded_stream(source, identity, request.app.state.session_revocations, on_revoked=on_revoked)

    async def close_stream() -> None:
        with move_on_after(3, shield=True):
            await stream.aclose()

    try:
        first = await anext(stream)
    except StopAsyncIteration as exc:
        if revoked:
            raise UnauthorizedError("会话已失效，请重新登录", code="SESSION_REVOKED") from exc
        raise ApplicationError("未收到语音音频，请重试", status_code=502, code="VOICE_EMPTY_AUDIO") from exc
    except BaseException:
        await close_stream()
        raise

    async def body() -> AsyncGenerator[bytes, None]:
        try:
            yield first
            async for chunk in stream:
                yield chunk
        except Exception as exc:
            logger.warning(
                "语音流在首帧之后中断",
                error_code=exc.code if isinstance(exc, ApplicationError) else type(exc).__name__,
            )
            raise
        finally:
            await close_stream()

    return StreamingResponse(
        body(), media_type=media_type, background=BackgroundTask(close_stream),
        headers={"Cache-Control": "no-store", "X-Accel-Buffering": "no", "X-Voice-Speed-Applied": "server"},
    )


@router.get("/config", response_model=VoiceConfig, summary="获取语音模型与私有音色")
async def get_voice_config(service: Service, user_id: UserId) -> VoiceConfig:
    return await service.config(user_id)


@router.post("/transcribe", response_model=Transcription, summary="转写用户的一轮语音")
async def transcribe(
    service: Service, user_id: UserId, model_id: ModelForm, audio: AudioFile,
) -> Transcription:
    await _limit("transcribe", user_id)
    data = await _read_upload(audio, MAX_ASR_WAV_BYTES, too_large_message="语音文件超过大小限制")
    return await service.transcribe(user_id, model_id, data)


@router.post("/enroll", response_model=VoiceProfileItem, summary="创建云端私有复刻音色")
async def enroll(
    service: Service, user_id: UserId, model_id: ModelForm,
    name: Annotated[str, Form(min_length=1, max_length=80)], audio: AudioFile,
) -> VoiceProfileItem:
    await _limit("enroll", user_id)
    data = await _read_upload(audio, MAX_ENROLL_WAV_BYTES, too_large_message="语音文件超过大小限制")
    return await service.enroll(user_id, model_id, name, data)


@router.post("/import-onnx", response_model=VoiceProfileItem, summary="导入自有音色模型包（自动识别 ONNX / GPT-SoVITS）")
async def import_onnx_voice(
    service: Service,
    user_id: UserId,
    name: Annotated[str, Form(min_length=1, max_length=80)],
    package: AudioFile,
) -> VoiceProfileItem:
    await _limit("enroll", user_id)
    limit = settings.voice.max_onnx_zip_bytes
    try:
        size = package.size
        if size is None:
            size = await to_thread.run_sync(package.file.seek, 0, SEEK_END)
        if size > limit:
            max_mb = max(1, limit // (1024 * 1024))
            raise ApplicationError(
                f"音色模型包超过大小限制（最大 {max_mb} MB）", status_code=413, code="VOICE_AUDIO_TOO_LARGE",
            )
        return await service.import_onnx_voice(user_id, name, package.file)
    finally:
        await package.close()


async def _voice_download(service: Service, user_id: UserId, voice_id: UUID) -> AsyncGenerator[tuple[str, Path], None]:
    async with service.open_onnx_voice_download(user_id, voice_id) as download:
        yield download


@router.get("/download/{voice_id}", response_class=FileResponse, summary="导出下载自有音色模型包")
async def download_onnx_voice(
    download: Annotated[tuple[str, Path], Depends(_voice_download, scope="request")],
) -> FileResponse:
    filename, archive = download
    encoded = quote(filename)
    return FileResponse(
        archive,
        media_type="application/zip",
        headers={
            "Content-Disposition": f"attachment; filename=\"voice.zip\"; filename*=UTF-8''{encoded}",
            "Cache-Control": "no-store",
        },
    )


@router.post("/delete", response_model=VoiceDeleteResponse, summary="删除私有音色")
async def delete_voice(service: Service, user_id: UserId, payload: VoiceDeleteRequest) -> VoiceDeleteResponse:
    return await service.delete(user_id, payload.voice_id, local_only=payload.local_only)


@router.post("/preview", response_class=StreamingResponse, summary="试听播报音色")
async def preview(
    request: Request, service: Service, identity: Identity, payload: PlaybackRequest,
) -> StreamingResponse:
    await _limit("synthesize", identity.user_id)
    source, media_type = await service.preview(identity.user_id, payload)
    return await _audio_response(request, identity, source, media_type=media_type)


@router.post("/barge-in", response_model=BargeInResponse, summary="两层语义打断判定（快速转写 + 上下文意图识别）")
async def voice_barge_in(
    service: Service,
    user_id: UserId,
    audio: AudioFile,
    asr_model_id: ModelForm,
    speaking_context: Annotated[str, Form()] = "",
    models: Annotated[str, Form()] = "{}",
) -> BargeInResponse:
    await _limit("transcribe", user_id)
    audio_bytes = await _read_upload(audio, MAX_ASR_WAV_BYTES, too_large_message="语音文件超过大小限制")
    try:
        parsed_models = json.loads(models or "{}")
        if not isinstance(parsed_models, dict):
            raise ValueError("models 必须为 JSON 对象")
    except (ValueError, TypeError) as exc:
        raise ApplicationError("打断判定参数格式无效", status_code=422, code="INVALID_VOICE_CHAT_INPUT") from exc
    transcription = await service.transcribe(user_id, asr_model_id, audio_bytes)
    return await evaluate_barge_in(
        user_id=user_id,
        text=transcription.text,
        speaking_context=speaking_context,
        models=parsed_models,
    )


@router.post("/chat/stream", response_class=StreamingResponse, summary="单连接流式语音对话（转写+生成+后端直推音频帧）")
async def voice_chat_stream(
    request: Request,
    service: Service,
    identity: Identity,
    thread_id: Annotated[UUID, Form()],
    asr_model_id: Annotated[ModelId, Form()],
    audio: Annotated[UploadFile | None, File()] = None,
    text: Annotated[str | None, Form()] = None,
    voice_id: Annotated[UUID | None, Form()] = None,
    system_model_id: Annotated[str | None, Form()] = None,
    speed: Annotated[float, Form(ge=VOICE_SPEED_MIN, le=VOICE_SPEED_MAX)] = 1.0,
    kb_ids: Annotated[str, Form()] = "[]",
    models: Annotated[str, Form()] = "{}",
) -> StreamingResponse:
    await _limit("synthesize", identity.user_id)
    audio_bytes: bytes | None = None
    if audio is not None:
        audio_bytes = await _read_upload(audio, MAX_ASR_WAV_BYTES, too_large_message="语音文件超过大小限制")
    elif not (text and text.strip()):
        raise ApplicationError("请提供语音音频或已转写文本", status_code=422, code="INVALID_VOICE_CHAT_INPUT")
    try:
        parsed_kb_ids = [UUID(item) for item in json.loads(kb_ids or "[]")]
        parsed_models = json.loads(models or "{}")
        if not isinstance(parsed_models, dict):
            raise ValueError("models 必须为 JSON 对象")
    except (ValueError, TypeError) as exc:
        raise ApplicationError("语音对话参数格式无效", status_code=422, code="INVALID_VOICE_CHAT_INPUT") from exc
    if (voice_id is None) == (not system_model_id):
        raise ApplicationError("请指定一个播报音色", status_code=422, code="INVALID_VOICE_CHAT_INPUT")

    clamped_speed = max(VOICE_SPEED_MIN, min(VOICE_SPEED_MAX, float(speed)))
    chat_service = get_chat_service(request)
    sse_gen = stream_voice_chat_sse(
        user_id=identity.user_id,
        thread_id=thread_id,
        audio_bytes=audio_bytes,
        text=text,
        asr_model_id=asr_model_id,
        voice_id=voice_id,
        system_model_id=system_model_id or None,
        speed=clamped_speed,
        kb_ids=parsed_kb_ids,
        models=parsed_models,
        voice_service=service,
        chat_service=chat_service,
    )
    async def guarded_sse() -> AsyncGenerator[str, None]:
        async with aclosing(guarded_stream(sse_gen, identity, request.app.state.session_revocations)) as stream:
            async for frame in stream:
                yield frame

    return StreamingResponse(
        guarded_sse(),
        media_type="text/event-stream",
        headers={"Cache-Control": "no-store", "X-Accel-Buffering": "no"},
    )


def _collect_sensevoice_assets(model_dir: Path) -> list[Path]:
    """收集端侧离线识别所需的 SenseVoiceSmall 权重与词表文件。"""
    if not is_sensevoice_ready(model_dir):
        return []
    assets: list[Path] = []
    for name in ("model.int8.onnx", "model.onnx"):
        candidate = model_dir / name
        if candidate.is_file():
            assets.append(candidate)
            break
    tokens = model_dir / "tokens.txt"
    if tokens.is_file():
        assets.append(tokens)
    return assets


_SENSEVOICE_ZIP_LOCK = threading.Lock()


def _inspect_sensevoice_assets(model_dir: Path) -> dict[str, object]:
    assets = _collect_sensevoice_assets(model_dir)
    size_bytes = sum(p.stat().st_size for p in assets) if assets else 0
    return {
        "id": "local:sensevoice-small",
        "ready": len(assets) >= 2,
        "size_bytes": size_bytes,
        "files": [p.name for p in assets],
    }


@router.get("/asr-model/info", summary="获取端侧 SenseVoiceSmall 离线模型元信息")
async def get_asr_model_info(_user_id: UserId) -> dict[str, object]:
    model_dir = Path(settings.voice.sensevoice_path)
    return await to_thread.run_sync(_inspect_sensevoice_assets, model_dir)


def _get_or_build_sensevoice_zip(assets: list[Path]) -> Path:
    """在磁盘缓存目录预构建并复用 SenseVoiceSmall ZIP，避免重复打包撑爆 /tmp tmpfs。"""
    cache_dir = Path(settings.voice.tmp_path)
    cache_dir.mkdir(parents=True, exist_ok=True)
    cached_zip = cache_dir / "sensevoice-small.zip"
    latest_asset_mtime = max((p.stat().st_mtime for p in assets), default=0.0)

    with _SENSEVOICE_ZIP_LOCK:
        if cached_zip.is_file():
            try:
                if cached_zip.stat().st_mtime >= latest_asset_mtime and cached_zip.stat().st_size > 0:
                    return cached_zip
            except OSError:
                pass
        fd, tmp_name = tempfile.mkstemp(prefix="sensevoice_mobile_", suffix=".zip", dir=cache_dir)
        os.close(fd)
        tmp_archive = Path(tmp_name)
        try:
            # ONNX 权重本身已高度压缩，使用 ZIP_STORED 避免 CPU 重复压缩开销
            with zipfile.ZipFile(tmp_archive, mode="w", compression=zipfile.ZIP_STORED) as zf:
                for asset in assets:
                    zf.write(asset, arcname=asset.name)
            os.replace(tmp_archive, cached_zip)
        except Exception:
            tmp_archive.unlink(missing_ok=True)
            raise
        return cached_zip


_pack_sensevoice_zip = _get_or_build_sensevoice_zip


@router.get("/asr-model/download", response_class=FileResponse, summary="下载端侧 SenseVoiceSmall 离线模型包")
async def download_asr_model(user_id: UserId) -> FileResponse:
    await enforce_rate_limit("voice-asr-download", str(user_id), 6)
    model_dir = Path(settings.voice.sensevoice_path)
    assets = await to_thread.run_sync(_collect_sensevoice_assets, model_dir)
    if len(assets) < 2:
        raise ApplicationError(
            "服务端尚未就绪 SenseVoiceSmall 模型文件，请稍后重试",
            status_code=503,
            code="ASR_MODEL_NOT_READY",
        )
    archive = await to_thread.run_sync(_get_or_build_sensevoice_zip, assets)
    return FileResponse(
        archive,
        media_type="application/zip",
        headers={
            "Content-Disposition": 'attachment; filename="sensevoice-small.zip"',
            "Cache-Control": "no-store",
        },
    )


@router.websocket("/ws")
async def voice_websocket(websocket: WebSocket) -> None:
    """全双工二进制实时语音 WebSocket 通道。"""
    voice_service: VoiceService = websocket.app.state.voice
    chat_service = get_chat_service(websocket)  # type: ignore[arg-type]
    await handle_voice_websocket(websocket, voice_service, chat_service)


@router.get("/webrtc/status", response_model=WebRtcStatusResponse, summary="查询 LiveKit WebRTC 实时语音通道可用状态")
async def get_webrtc_status(_user_id: UserId) -> WebRtcStatusResponse:
    status = get_livekit_session_manager().get_status()
    return WebRtcStatusResponse(**status)


@router.post("/webrtc/session", response_model=WebRtcSessionResponse, summary="创建 LiveKit WebRTC 语音房间并签发接入令牌")
async def create_webrtc_session(
    request: Request,
    service: Service,
    identity: Identity,
    payload: WebRtcSessionRequest,
) -> WebRtcSessionResponse:
    await _limit("synthesize", identity.user_id)
    chat_service = get_chat_service(request)
    session = await get_livekit_session_manager().create_session(
        user_id=identity.user_id,
        initial_cfg=payload.model_dump(),
        voice_service=service,
        chat_service=chat_service,
        session_id=identity.sid,
        revocations=getattr(request.app.state, "session_revocations", None),
    )
    return WebRtcSessionResponse(**session)
