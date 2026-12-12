"""全双工二进制 WebSocket 实时语音对话通道（WS /api/voice/ws）：

作为 VoiceTurnPipeline 的薄 WebSocket 适配器，仅管理长连接生命周期、鉴权、会话吊销监听与帧编解码；
流式断句、并发有序 TTS、合规级联取消与 24kHz PCM 增量解码分别由 VoiceTurnPipeline 与 StreamingPcmDecoder 承载。
"""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from contextlib import nullcontext, suppress
import json
import math
from typing import Any
from uuid import UUID

from fastapi import WebSocket, WebSocketDisconnect

from app.core.config import settings
from app.core.exceptions import ApplicationError, UnauthorizedError
from app.core.security import decode_access_token
from app.infra.database import open_session
from app.infra.redis import enforce_rate_limit
from app.infra.speech import (
    MAX_ASR_WAV_BYTES,
    PCM_STREAM_MEDIA_TYPE,
    PCM_STREAM_SAMPLE_RATE,
    StreamingPcmDecoder,
    pcm16_to_wav,
)
from app.modules.auth.sessions import AccessIdentity, authorized_user
from app.modules.auth.streams import _wait_for_revocation
from app.modules.runs.service import ChatService

from .pipeline import FastSentenceSplitter, VoiceTurnInput, VoiceTurnPipeline
from .schemas import VOICE_SPEED_MAX, VOICE_SPEED_MIN
from .service import VoiceService

__all__ = [
    "FastSentenceSplitter",
    "PCM_STREAM_MEDIA_TYPE",
    "PCM_STREAM_SAMPLE_RATE",
    "StreamingPcmDecoder",
    "handle_voice_websocket",
]


class _WsVoiceTransportAdapter:
    """将 VoiceTurnPipeline 回调映射为全双工 WebSocket JSON 控制帧与二进制音频帧。"""

    def __init__(
        self,
        *,
        turn_id: int,
        send_json: Callable[[dict[str, Any]], Awaitable[None]],
        send_audio: Callable[[int, int, str, bytes], Awaitable[None]],
    ) -> None:
        self._turn_id = turn_id
        self._send_json = send_json
        self._send_audio = send_audio

    async def on_transcript(self, text: str) -> None:
        await self._send_json({"type": "transcript", "turn_id": self._turn_id, "text": text})

    async def on_chat_event(self, event: str, data: dict[str, Any]) -> None:
        if event == "token":
            content = data.get("content")
            if isinstance(content, str) and content:
                await self._send_json({"type": "token", "turn_id": self._turn_id, "content": content})
        elif event == "error":
            await self._send_json({
                "type": "error",
                "code": "CHAT_ERROR",
                "message": str(data.get("message") or "对话生成失败"),
            })

    async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None:
        await self._send_audio(self._turn_id, seq, media_type, audio)

    async def on_audio_error(self, seq: int, message: str) -> None:
        await self._send_json({"type": "error", "code": "TTS_FAILED", "message": message})

    async def on_audio_abort(self) -> None:
        await self._send_json({"type": "audio_abort", "turn_id": self._turn_id})

    async def on_compliance_violation(self, data: dict[str, Any]) -> None:
        await self._send_json({
            "type": "error",
            "code": "COMPLIANCE_VIOLATION",
            "message": "当前回复触发内容安全策略已中止播报",
        })

    async def on_error(self, code: str, message: str) -> None:
        await self._send_json({"type": "error", "code": code, "message": message})

    async def on_done(self, status: str, payload: dict[str, Any] | None = None) -> None:
        await self._send_json({"type": "done", "turn_id": self._turn_id, "status": status})


_MAX_WS_CONNECTIONS_PER_USER = 4
_ACTIVE_WS_BY_USER: dict[int, int] = {}


def _check_ws_origin(websocket: WebSocket) -> None:
    """仅当客户端发送 Origin 头（浏览器环境）时校验白名单，放行原生移动端无 Origin 连接。"""
    origin = websocket.headers.get("origin")
    if not origin:
        return
    http_scheme = "https" if websocket.url.scheme == "wss" else "http"
    same_origin = f"{http_scheme}://{websocket.url.netloc}"
    if origin != same_origin and origin not in settings.app.cors_origins:
        raise ApplicationError("WebSocket 来源不受信任", code="WS_ORIGIN_FORBIDDEN", status_code=403)


async def _authenticate_ws(websocket: WebSocket) -> AccessIdentity:
    auth_header = websocket.headers.get("authorization", "")
    token = ""
    if auth_header.lower().startswith("bearer "):
        token = auth_header[7:].strip()
    if not token:
        token = (websocket.query_params.get("token") or "").strip()
    if not token:
        raise UnauthorizedError("缺少认证令牌")

    payload = decode_access_token(token)
    try:
        identity = AccessIdentity(int(payload["sub"]), UUID(payload["sid"]))
    except (ValueError, TypeError, KeyError, AttributeError) as exc:
        raise UnauthorizedError("访问令牌标识无效", code="INVALID_TOKEN") from exc

    async with open_session() as session:
        user = await authorized_user(session, identity)
        if user is None:
            raise UnauthorizedError("会话已失效，请重新登录", code="SESSION_REVOKED")
    return identity


async def handle_voice_websocket(
    websocket: WebSocket,
    voice_service: VoiceService,
    chat_service: ChatService,
) -> None:
    """管理单条全双工语音 WebSocket 连接生命周期。"""
    try:
        _check_ws_origin(websocket)
    except ApplicationError as exc:
        await websocket.close(code=4403, reason=exc.message[:100])
        return

    try:
        identity = await _authenticate_ws(websocket)
    except UnauthorizedError as exc:
        await websocket.accept()
        await websocket.close(code=4401, reason=exc.message[:100])
        return

    current_conns = _ACTIVE_WS_BY_USER.get(identity.user_id, 0)
    if current_conns >= _MAX_WS_CONNECTIONS_PER_USER:
        await websocket.accept()
        await websocket.close(code=4429, reason="并发语音连接数超限")
        return
    _ACTIVE_WS_BY_USER[identity.user_id] = current_conns + 1
    revoke_watcher: asyncio.Task[None] | None = None
    active_turn_task: asyncio.Task[None] | None = None

    try:
        await websocket.accept()
        send_lock = asyncio.Lock()

        async def send_json_safe(payload: dict[str, Any]) -> None:
            async with send_lock:
                await websocket.send_text(json.dumps(payload, ensure_ascii=False))

        async def send_audio_frame(turn_id: int, seq: int, media_type: str, raw_audio: bytes) -> None:
            async with send_lock:
                await websocket.send_text(
                    json.dumps(
                        {
                            "type": "audio_meta",
                            "turn_id": turn_id,
                            "seq": seq,
                            "media_type": media_type,
                        },
                        ensure_ascii=False,
                    )
                )
                await websocket.send_bytes(raw_audio)

        pipeline = VoiceTurnPipeline(
            voice_service=voice_service,
            chat_service=chat_service,
            splitter_factory=FastSentenceSplitter,
            stop_on_compliance_violation=True,
            stop_on_chat_error=True,
            default_error_code="VOICE_WS_ERROR",
        )

        session_cfg: dict[str, Any] = {
            "thread_id": None,
            "asr_model_id": "local:sensevoice-small",
            "voice_id": None,
            "system_model_id": "local:edge-tts:zh-CN-XiaoxiaoNeural",
            "speed": 1.0,
            "kb_ids": [],
            "models": {},
            "stream_pcm": False,
            "client_tts": False,
        }
        pcm_buffer = bytearray()
        turn_counter = 0

        async def cancel_active_turn(*, notify_abort: bool = False) -> None:
            nonlocal active_turn_task
            task = active_turn_task
            active_turn_task = None
            if task is not None and not task.done():
                task.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await task
            if notify_abort:
                with suppress(Exception):
                    await send_json_safe({"type": "audio_abort", "turn_id": turn_counter})

        async def run_turn(turn_id: int, wav_bytes: bytes | None, pre_text: str | None) -> None:
            thread_raw = session_cfg.get("thread_id")
            if not thread_raw:
                await send_json_safe({"type": "error", "code": "MISSING_THREAD", "message": "缺少会话 ID"})
                await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
                return
            try:
                thread_uuid = UUID(str(thread_raw))
            except ValueError:
                await send_json_safe({"type": "error", "code": "INVALID_THREAD", "message": "会话 ID 格式无效"})
                await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
                return

            raw_voice_id = session_cfg.get("voice_id")
            raw_kb_ids = session_cfg.get("kb_ids")
            raw_speed = session_cfg.get("speed")
            raw_models = session_cfg.get("models")
            try:
                voice_uuid = UUID(str(raw_voice_id)) if raw_voice_id else None
                if raw_kb_ids is None:
                    kb_ids: list[UUID] = []
                elif isinstance(raw_kb_ids, list):
                    kb_ids = [UUID(str(x)) for x in raw_kb_ids]
                else:
                    raise TypeError("kb_ids 必须为数组")

                speed_val = 1.0 if raw_speed is None else float(raw_speed)
                if not math.isfinite(speed_val):
                    raise ValueError("speed 必须为有限数值")
                speed = max(VOICE_SPEED_MIN, min(VOICE_SPEED_MAX, speed_val))

                if raw_models is None:
                    models_map: dict[str, str] = {}
                elif isinstance(raw_models, dict) and all(
                    isinstance(k, str) and isinstance(v, str) for k, v in raw_models.items()
                ):
                    models_map = dict(raw_models)
                else:
                    raise TypeError("models 必须为字符串键值映射")
            except (ValueError, TypeError):
                await send_json_safe({"type": "error", "code": "INVALID_SESSION_CONFIG", "message": "会话参数格式无效"})
                await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
                return

            turn_input = VoiceTurnInput(
                user_id=identity.user_id,
                thread_id=thread_uuid,
                asr_model_id=str(session_cfg.get("asr_model_id") or "local:sensevoice-small"),
                voice_id=voice_uuid,
                system_model_id=str(session_cfg.get("system_model_id")) if session_cfg.get("system_model_id") else None,
                speed=speed,
                kb_ids=kb_ids,
                models=models_map,
                audio_bytes=wav_bytes,
                text=pre_text,
                stream_pcm=bool(session_cfg.get("stream_pcm")),
                skip_tts=bool(session_cfg.get("client_tts")),
                max_tts_concurrency=4,
            )
            adapter = _WsVoiceTransportAdapter(
                turn_id=turn_id,
                send_json=send_json_safe,
                send_audio=send_audio_frame,
            )
            await send_json_safe({"type": "turn_start", "turn_id": turn_id})
            await pipeline.execute(turn_input, adapter)

        revocations = getattr(websocket.app.state, "session_revocations", None)
        revoke_ctx = revocations.subscribe(identity.sid) if revocations is not None else nullcontext(None)

        async def _watch_session_revocation(signal: asyncio.Event) -> None:
            await _wait_for_revocation(identity, signal)
            await cancel_active_turn(notify_abort=True)
            with suppress(Exception):
                await send_json_safe({"type": "error", "code": "SESSION_REVOKED", "message": "会话已失效，请重新登录"})
            with suppress(Exception):
                await websocket.close(code=4401, reason="会话已失效")

        await send_json_safe({"type": "ready"})

        with revoke_ctx as revoke_signal:
            if revoke_signal is not None:
                revoke_watcher = asyncio.create_task(_watch_session_revocation(revoke_signal))
            while True:
                msg = await websocket.receive()
                if msg.get("type") == "websocket.disconnect":
                    break

                raw_bytes = msg.get("bytes")
                if raw_bytes is not None:
                    if len(pcm_buffer) + len(raw_bytes) <= MAX_ASR_WAV_BYTES - 44:
                        pcm_buffer.extend(raw_bytes)
                    continue

                raw_text = msg.get("text")
                if not raw_text:
                    continue
                try:
                    data = json.loads(raw_text)
                except json.JSONDecodeError:
                    continue
                if not isinstance(data, dict):
                    continue

                cmd = data.get("type")
                if cmd == "ping":
                    await send_json_safe({"type": "pong"})
                elif cmd == "session_start":
                    for key in (
                        "thread_id",
                        "asr_model_id",
                        "voice_id",
                        "system_model_id",
                        "speed",
                        "kb_ids",
                        "models",
                        "stream_pcm",
                        "client_tts",
                    ):
                        if key in data:
                            session_cfg[key] = data[key]
                    if data.get("voice_id") and "system_model_id" not in data:
                        session_cfg["system_model_id"] = None
                    elif data.get("system_model_id") and "voice_id" not in data:
                        session_cfg["voice_id"] = None
                    pcm_buffer.clear()
                    await send_json_safe({"type": "ready"})
                elif cmd == "interrupt":
                    pcm_buffer.clear()
                    await cancel_active_turn(notify_abort=True)
                elif cmd == "speech_end":
                    pcm_snapshot = bytes(pcm_buffer)
                    pcm_buffer.clear()
                    if not pcm_snapshot:
                        continue
                    try:
                        await enforce_rate_limit("voice-ws-turn", str(identity.user_id), settings.redis.runs_per_minute)
                    except ApplicationError as exc:
                        await send_json_safe({"type": "error", "code": exc.code, "message": exc.message})
                        continue
                    await cancel_active_turn(notify_abort=False)
                    turn_counter += 1
                    active_turn_task = asyncio.create_task(
                        run_turn(turn_counter, pcm16_to_wav(pcm_snapshot), None)
                    )
                elif cmd == "text_turn":
                    text = str(data.get("text") or "").strip()
                    pcm_buffer.clear()
                    if not text:
                        continue
                    try:
                        await enforce_rate_limit("voice-ws-turn", str(identity.user_id), settings.redis.runs_per_minute)
                    except ApplicationError as exc:
                        await send_json_safe({"type": "error", "code": exc.code, "message": exc.message})
                        continue
                    await cancel_active_turn(notify_abort=False)
                    turn_counter += 1
                    active_turn_task = asyncio.create_task(run_turn(turn_counter, None, text))
    except WebSocketDisconnect:
        pass
    finally:
        remaining = _ACTIVE_WS_BY_USER.get(identity.user_id, 1) - 1
        if remaining <= 0:
            _ACTIVE_WS_BY_USER.pop(identity.user_id, None)
        else:
            _ACTIVE_WS_BY_USER[identity.user_id] = remaining
        if revoke_watcher is not None and not revoke_watcher.done():
            revoke_watcher.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await revoke_watcher
        if active_turn_task is not None and not active_turn_task.done():
            active_turn_task.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await active_turn_task
