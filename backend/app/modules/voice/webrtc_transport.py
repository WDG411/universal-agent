"""LiveKit WebRTC 令牌签发、房间有界命令队列与 20ms PCM 音频传输适配器。"""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from contextlib import suppress
import time
from typing import Any

import jwt

from app.core.logging import get_logger
from app.infra.speech import PCM_STREAM_SAMPLE_RATE

from .webrtc_telemetry import TurnTelemetry

logger = get_logger(__name__)

# LiveKit 24kHz 单声道 20ms 音频帧：480 samples * 2 bytes = 960 bytes
LIVEKIT_OUT_SAMPLE_RATE = PCM_STREAM_SAMPLE_RATE
LIVEKIT_OUT_CHANNELS = 1
LIVEKIT_FRAME_SAMPLES = LIVEKIT_OUT_SAMPLE_RATE // 50  # 20ms
LIVEKIT_FRAME_BYTES = LIVEKIT_FRAME_SAMPLES * 2
DATA_CMD_QUEUE_MAXSIZE = 64

_LIVEKIT_OUT_SAMPLE_RATE = LIVEKIT_OUT_SAMPLE_RATE
_LIVEKIT_OUT_CHANNELS = LIVEKIT_OUT_CHANNELS
_LIVEKIT_FRAME_SAMPLES = LIVEKIT_FRAME_SAMPLES
_LIVEKIT_FRAME_BYTES = LIVEKIT_FRAME_BYTES
_DATA_CMD_QUEUE_MAXSIZE = DATA_CMD_QUEUE_MAXSIZE


def build_livekit_token(
    *,
    api_key: str,
    api_secret: str,
    identity: str,
    room_name: str,
    name: str | None = None,
    ttl_seconds: int = 3600,
) -> str:
    """按 LiveKit AccessToken 规范签发 HS256 JWT（复用 PyJWT，无需额外依赖）。"""
    now = int(time.time())
    payload: dict[str, Any] = {
        "iss": api_key,
        "sub": identity,
        "nbf": now - 5,
        "exp": now + max(60, ttl_seconds),
        "jti": identity,
        "video": {
            "roomJoin": True,
            "room": room_name,
            "canPublish": True,
            "canSubscribe": True,
            "canPublishData": True,
        },
    }
    if name:
        payload["name"] = name
    token = jwt.encode(payload, api_secret, algorithm="HS256")
    return token if isinstance(token, str) else token.decode("utf-8")


class RoomCommandQueue:
    """单房间有界命令队列（Actor/Queue 模式），串行消费 DataChannel 指令并消除任务泄漏与竞态。"""

    def __init__(
        self,
        *,
        room_name: str,
        handler: Callable[[dict[str, Any]], Awaitable[None]],
        maxsize: int = DATA_CMD_QUEUE_MAXSIZE,
    ) -> None:
        self._room_name = room_name
        self._handler = handler
        self._queue: asyncio.Queue[dict[str, Any] | None] = asyncio.Queue(maxsize=maxsize)
        self._consumer_task: asyncio.Task[None] | None = None
        self._closed = False

    def start(self) -> asyncio.Task[None]:
        if self._consumer_task is None:
            self._consumer_task = asyncio.create_task(
                self._consume_loop(),
                name=f"livekit-cmd-{self._room_name}",
            )
        return self._consumer_task

    def enqueue(self, payload: dict[str, Any]) -> bool:
        if self._closed:
            return False
        try:
            self._queue.put_nowait(payload)
            return True
        except asyncio.QueueFull:
            logger.warning(
                "LiveKit DataChannel 命令队列已满，丢弃指令",
                room=self._room_name,
                cmd=payload.get("type"),
            )
            return False

    async def _consume_loop(self) -> None:
        while True:
            item = await self._queue.get()
            try:
                if item is None:
                    return
                await self._handler(item)
            except asyncio.CancelledError:
                raise
            except Exception:  # noqa: BLE001
                logger.exception(
                    "LiveKit DataChannel 命令处理异常",
                    room=self._room_name,
                    cmd=item.get("type") if isinstance(item, dict) else None,
                )
            finally:
                self._queue.task_done()

    async def close(self) -> None:
        self._closed = True
        task = self._consumer_task
        if task is None:
            return
        if not task.done():
            task.cancel()
        with suppress(asyncio.CancelledError, Exception):
            await task
        self._consumer_task = None


class LiveKitVoiceTransportAdapter:
    """将 VoiceTurnPipeline 回调映射为 LiveKit AudioSource 音频流与可靠 DataChannel JSON 事件。"""

    def __init__(
        self,
        *,
        turn_id: int,
        send_json: Callable[[dict[str, Any]], Awaitable[None]],
        capture_pcm24k: Callable[[bytes], Awaitable[None]],
        clear_audio: Callable[[], None],
        telemetry: TurnTelemetry | None = None,
    ) -> None:
        self._turn_id = turn_id
        self._send_json = send_json
        self._capture_pcm24k = capture_pcm24k
        self._clear_audio = clear_audio
        self._telemetry = telemetry
        self._pcm_remainder = bytearray()

    async def on_transcript(self, text: str) -> None:
        if self._telemetry is not None:
            self._telemetry.mark_asr_done()
        await self._send_json({"type": "transcript", "turn_id": self._turn_id, "text": text})

    async def on_chat_event(self, event: str, data: dict[str, Any]) -> None:
        if event == "token":
            content = data.get("content")
            if isinstance(content, str) and content:
                if self._telemetry is not None:
                    self._telemetry.mark_llm_first_token()
                await self._send_json({"type": "token", "turn_id": self._turn_id, "content": content})
        elif event == "error":
            await self._send_json({
                "type": "error",
                "code": "CHAT_ERROR",
                "message": str(data.get("message") or "对话生成失败"),
            })

    async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None:
        del seq, media_type
        if not audio:
            return
        self._pcm_remainder.extend(audio)
        while len(self._pcm_remainder) >= LIVEKIT_FRAME_BYTES:
            chunk = bytes(self._pcm_remainder[:LIVEKIT_FRAME_BYTES])
            del self._pcm_remainder[:LIVEKIT_FRAME_BYTES]
            await self._capture_pcm24k(chunk)
            if self._telemetry is not None:
                self._telemetry.mark_audio_published()

    async def flush_audio(self) -> None:
        if self._pcm_remainder:
            pad_len = LIVEKIT_FRAME_BYTES - len(self._pcm_remainder)
            self._pcm_remainder.extend(b"\x00" * pad_len)
            chunk = bytes(self._pcm_remainder)
            self._pcm_remainder.clear()
            await self._capture_pcm24k(chunk)
            if self._telemetry is not None:
                self._telemetry.mark_audio_published()

    async def on_audio_error(self, seq: int, message: str) -> None:
        del seq
        await self._send_json({"type": "error", "code": "TTS_FAILED", "message": message})

    async def on_audio_abort(self) -> None:
        self._pcm_remainder.clear()
        self._clear_audio()
        await self._send_json({"type": "audio_abort", "turn_id": self._turn_id})

    async def on_compliance_violation(self, data: dict[str, Any]) -> None:
        del data
        self._pcm_remainder.clear()
        self._clear_audio()
        await self._send_json({
            "type": "error",
            "code": "COMPLIANCE_VIOLATION",
            "message": "当前回复触发内容安全策略已中止播报",
        })

    async def on_error(self, code: str, message: str) -> None:
        await self._send_json({"type": "error", "code": code, "message": message})

    async def on_done(self, status: str, payload: dict[str, Any] | None = None) -> None:
        del payload
        await self.flush_audio()
        if self._telemetry is not None:
            self._telemetry.mark_done(status)
        await self._send_json({"type": "done", "turn_id": self._turn_id, "status": status})


_RoomCommandQueue = RoomCommandQueue
_LiveKitVoiceTransportAdapter = LiveKitVoiceTransportAdapter
