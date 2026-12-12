"""LiveKit WebRTC 实时语音房间会话管理与服务端 Agent 参与者适配器。

与 `/api/voice/ws` 共用同一套 `VoiceTurnPipeline`（ASR → LLM → TTS / 端侧 client_tts），
通过 LiveKit SFU 提供 UDP/Opus 媒体通道与可靠 DataChannel 控制信令，天然支持后续视频/屏幕共享扩展。
"""

from __future__ import annotations

import asyncio
from collections import deque
from collections.abc import Awaitable, Callable
from contextlib import suppress
from dataclasses import dataclass
import json
import math
import time
from typing import Any
from uuid import UUID, uuid4

import jwt
import numpy as np

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.redis import enforce_rate_limit
from app.infra.speech import (
    MAX_ASR_WAV_BYTES,
    PCM_STREAM_SAMPLE_RATE,
    pcm16_to_wav,
)
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import _wait_for_revocation
from app.modules.runs.service import ChatService

from .pipeline import FastSentenceSplitter, VoiceTurnInput, VoiceTurnPipeline
from .schemas import VOICE_SPEED_MAX, VOICE_SPEED_MIN
from .service import VoiceService

logger = get_logger(__name__)

# LiveKit 24kHz 单声道 20ms 音频帧：480 samples * 2 bytes = 960 bytes
_LIVEKIT_OUT_SAMPLE_RATE = PCM_STREAM_SAMPLE_RATE
_LIVEKIT_OUT_CHANNELS = 1
_LIVEKIT_FRAME_SAMPLES = _LIVEKIT_OUT_SAMPLE_RATE // 50  # 20ms
_LIVEKIT_FRAME_BYTES = _LIVEKIT_FRAME_SAMPLES * 2
_ROOM_IDLE_TIMEOUT_SECONDS = 600.0
_DATA_CMD_QUEUE_MAXSIZE = 64
_MAX_ROOMS_PER_USER = 3


class _RoomCommandQueue:
    """单房间有界命令队列（Actor/Queue 模式），串行消费 DataChannel 指令并消除任务泄漏与竞态。"""

    def __init__(
        self,
        *,
        room_name: str,
        handler: Callable[[dict[str, Any]], Awaitable[None]],
        maxsize: int = _DATA_CMD_QUEUE_MAXSIZE,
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


def _try_import_livekit_rtc() -> Any | None:
    try:
        import livekit.rtc as rtc  # type: ignore[import-not-found]
        return rtc
    except Exception:  # noqa: BLE001
        return None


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


@dataclass(frozen=True, slots=True)
class _ServerVadResult:
    """服务端 16kHz PCM 帧 VAD 判定结果。"""

    speech_started: bool = False
    speech_ended: bool = False
    barge_in: bool = False
    utterance_wav: bytes | None = None
    amplitude: float = 0.0


class _ServerVadSegmenter:
    """服务端低延迟自适应底噪 VAD 分段器（与 Android/Web 本地 420ms 尾静音切分对齐）。

    直接消费 LiveKit 解码后的 16kHz 单声道 PCM16 帧，结合非语音帧 EMA 底噪追踪、
    动态 SNR 门限以及过零率（ZCR）语音合理性守卫，消除 LiveKit SFU
    ActiveSpeakersChanged 的 ~2s 静默保持滞后，同时抑制稳态背景噪声与高频嘶声误触发。
    """

    def __init__(
        self,
        *,
        sample_rate: int = 16_000,
        speech_rms_threshold: float = 0.022,
        barge_in_rms_threshold: float = 0.045,
        barge_in_min_ms: float = 180.0,
        silence_end_ms: float = 420.0,
        min_speech_ms: float = 260.0,
        pre_roll_ms: float = 200.0,
        max_utterance_ms: float = 30_000.0,
        speech_snr_ratio: float = 2.4,
        barge_in_snr_ratio: float = 3.2,
        initial_noise_floor_rms: float = 0.008,
        noise_floor_min: float = 0.003,
        noise_floor_max: float = 0.08,
        noise_alpha_up: float = 0.04,
        noise_alpha_down: float = 0.15,
        zcr_min: float = 0.008,
        zcr_max: float = 0.42,
    ) -> None:
        self._sample_rate = sample_rate
        self._speech_rms = speech_rms_threshold
        self._barge_in_rms = barge_in_rms_threshold
        self._barge_in_min_ms = barge_in_min_ms
        self._silence_end_ms = silence_end_ms
        self._min_speech_ms = min_speech_ms
        self._speech_snr_ratio = speech_snr_ratio
        self._barge_in_snr_ratio = barge_in_snr_ratio
        self._noise_floor_min = noise_floor_min
        self._noise_floor_max = noise_floor_max
        self._noise_alpha_up = noise_alpha_up
        self._noise_alpha_down = noise_alpha_down
        self._zcr_min = zcr_min
        self._zcr_max = zcr_max
        self._noise_floor_rms = min(
            noise_floor_max,
            max(noise_floor_min, initial_noise_floor_rms),
        )
        self._pre_roll_max_bytes = int(sample_rate * 2 * pre_roll_ms / 1000.0)
        self._max_utterance_bytes = min(
            MAX_ASR_WAV_BYTES,
            int(sample_rate * 2 * max_utterance_ms / 1000.0),
        )
        self._pre_roll: deque[bytes] = deque()
        self._pre_roll_bytes = 0
        self._speech_buf = bytearray()
        self._in_speech = False
        self._speech_ms = 0.0
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0

    @property
    def in_speech(self) -> bool:
        return self._in_speech

    @property
    def noise_floor_rms(self) -> float:
        return self._noise_floor_rms

    @property
    def effective_speech_rms(self) -> float:
        return max(self._speech_rms, self._noise_floor_rms * self._speech_snr_ratio)

    @property
    def effective_barge_in_rms(self) -> float:
        return max(self._barge_in_rms, self._noise_floor_rms * self._barge_in_snr_ratio)

    def reset(self) -> None:
        self._pre_roll.clear()
        self._pre_roll_bytes = 0
        self._speech_buf.clear()
        self._in_speech = False
        self._speech_ms = 0.0
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0

    def _push_pre_roll(self, raw: bytes) -> None:
        self._pre_roll.append(raw)
        self._pre_roll_bytes += len(raw)
        while self._pre_roll_bytes > self._pre_roll_max_bytes and self._pre_roll:
            removed = self._pre_roll.popleft()
            self._pre_roll_bytes -= len(removed)

    def _update_noise_floor(self, rms: float) -> None:
        alpha = self._noise_alpha_down if rms < self._noise_floor_rms else self._noise_alpha_up
        updated = (1.0 - alpha) * self._noise_floor_rms + alpha * rms
        self._noise_floor_rms = min(self._noise_floor_max, max(self._noise_floor_min, updated))

    def _is_speech_plausible(self, zcr: float) -> bool:
        return self._zcr_min <= zcr <= self._zcr_max

    @staticmethod
    def _analyze_frame(raw: bytes) -> tuple[float, float, float]:
        sample_count = len(raw) // 2
        if sample_count <= 0:
            return 0.0, 0.0, 0.0
        arr = np.frombuffer(raw[: sample_count * 2], dtype="<i2").astype(np.float32)
        rms = float(np.sqrt(np.mean(arr * arr))) / 32768.0
        if sample_count < 2:
            zcr = 0.0
        else:
            signs = arr >= 0.0
            zcr = float(np.count_nonzero(signs[1:] != signs[:-1])) / float(sample_count - 1)
        amplitude = float(min(1.0, max(0.0, rms * 4.0)))
        return rms, zcr, amplitude

    def feed(self, raw: bytes, *, ai_active: bool = False) -> _ServerVadResult:
        sample_count = len(raw) // 2
        if sample_count <= 0:
            return _ServerVadResult()

        frame_ms = (sample_count * 1000.0) / self._sample_rate
        rms, zcr, amplitude = self._analyze_frame(raw)

        if not self._in_speech:
            self._push_pre_roll(raw)
            speech_plausible = self._is_speech_plausible(zcr)
            if ai_active:
                barge_in_thr = self.effective_barge_in_rms
                if rms >= barge_in_thr and speech_plausible:
                    self._barge_in_accum_ms += frame_ms
                    if self._barge_in_accum_ms >= self._barge_in_min_ms:
                        self._in_speech = True
                        self._speech_buf.clear()
                        for chunk in self._pre_roll:
                            self._speech_buf.extend(chunk)
                        self._pre_roll.clear()
                        self._pre_roll_bytes = 0
                        self._speech_ms = self._barge_in_accum_ms
                        self._silence_ms = 0.0
                        self._barge_in_accum_ms = 0.0
                        return _ServerVadResult(
                            speech_started=True,
                            barge_in=True,
                            amplitude=amplitude,
                        )
                else:
                    self._barge_in_accum_ms = 0.0
                    if rms < self._noise_floor_rms:
                        self._update_noise_floor(rms)
                return _ServerVadResult(amplitude=amplitude)

            self._barge_in_accum_ms = 0.0
            speech_thr = self.effective_speech_rms
            if rms >= speech_thr and speech_plausible:
                self._in_speech = True
                self._speech_buf.clear()
                for chunk in self._pre_roll:
                    self._speech_buf.extend(chunk)
                self._pre_roll.clear()
                self._pre_roll_bytes = 0
                self._speech_ms = frame_ms
                self._silence_ms = 0.0
                return _ServerVadResult(speech_started=True, amplitude=amplitude)
            self._update_noise_floor(rms)
            return _ServerVadResult(amplitude=amplitude)

        self._speech_buf.extend(raw)
        speech_thr = self.effective_speech_rms
        if rms >= speech_thr:
            self._speech_ms += frame_ms
            self._silence_ms = 0.0
        else:
            self._silence_ms += frame_ms
            if rms < self._noise_floor_rms:
                self._update_noise_floor(rms)

        if self._silence_ms >= self._silence_end_ms or len(self._speech_buf) >= self._max_utterance_bytes:
            wav: bytes | None = None
            if self._speech_ms >= self._min_speech_ms and self._speech_buf:
                wav = pcm16_to_wav(bytes(self._speech_buf), sample_rate=self._sample_rate)
            self._speech_buf.clear()
            self._in_speech = False
            self._speech_ms = 0.0
            self._silence_ms = 0.0
            return _ServerVadResult(speech_ended=True, utterance_wav=wav, amplitude=amplitude)

        return _ServerVadResult(amplitude=amplitude)

    def force_flush(self) -> bytes | None:
        """客户端显式提交 speech_end 时，若服务端 VAD 仍在收音则立即切分；若已自动提交则幂等跳过。"""
        wav: bytes | None = None
        if self._in_speech and self._speech_ms >= self._min_speech_ms and self._speech_buf:
            wav = pcm16_to_wav(bytes(self._speech_buf), sample_rate=self._sample_rate)
        self._speech_buf.clear()
        self._in_speech = False
        self._speech_ms = 0.0
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0
        return wav


@dataclass(slots=True)
class _TurnTelemetry:
    """单轮 WebRTC 语音交互延迟与 QoS 遥测记录（基于单调时钟）。"""

    turn_id: int
    trigger: str
    started_at: float
    asr_done_at: float | None = None
    llm_first_token_at: float | None = None
    first_audio_at: float | None = None
    completed_at: float | None = None
    status: str = "running"
    audio_frames_published: int = 0

    def mark_asr_done(self, now: float | None = None) -> None:
        if self.trigger == "text_turn":
            return
        if self.asr_done_at is None:
            self.asr_done_at = time.monotonic() if now is None else now

    def mark_llm_first_token(self, now: float | None = None) -> None:
        if self.llm_first_token_at is None:
            self.llm_first_token_at = time.monotonic() if now is None else now

    def mark_audio_published(self, now: float | None = None) -> None:
        self.audio_frames_published += 1
        if self.first_audio_at is None:
            self.first_audio_at = time.monotonic() if now is None else now

    def mark_done(self, status: str, now: float | None = None) -> None:
        self.status = status
        if self.completed_at is None:
            self.completed_at = time.monotonic() if now is None else now

    @property
    def asr_ms(self) -> float | None:
        if self.asr_done_at is None:
            return None
        return round(max(0.0, (self.asr_done_at - self.started_at) * 1000.0), 1)

    @property
    def llm_first_token_ms(self) -> float | None:
        if self.llm_first_token_at is None:
            return None
        anchor = self.asr_done_at if self.asr_done_at is not None else self.started_at
        return round(max(0.0, (self.llm_first_token_at - anchor) * 1000.0), 1)

    @property
    def ttfa_ms(self) -> float | None:
        if self.first_audio_at is None:
            return None
        return round(max(0.0, (self.first_audio_at - self.started_at) * 1000.0), 1)

    @property
    def total_ms(self) -> float | None:
        if self.completed_at is None:
            return None
        return round(max(0.0, (self.completed_at - self.started_at) * 1000.0), 1)

    def to_log_fields(self) -> dict[str, Any]:
        return {
            "turn_id": self.turn_id,
            "trigger": self.trigger,
            "status": self.status,
            "asr_ms": self.asr_ms,
            "llm_first_token_ms": self.llm_first_token_ms,
            "ttfa_ms": self.ttfa_ms,
            "total_ms": self.total_ms,
            "audio_frames_published": self.audio_frames_published,
        }


@dataclass(slots=True)
class _SessionTelemetry:
    """单房间 WebRTC 会话级 QoS 计数器与持续时长统计。"""

    room_name: str
    user_id: int
    started_at: float
    turns_started: int = 0
    turns_completed: int = 0
    turns_cancelled: int = 0
    turns_failed: int = 0
    barge_in_count: int = 0

    def record_turn_start(self) -> None:
        self.turns_started += 1

    def record_turn_completed(self) -> None:
        self.turns_completed += 1

    def record_turn_cancelled(self) -> None:
        self.turns_cancelled += 1

    def record_turn_failed(self) -> None:
        self.turns_failed += 1

    def record_barge_in(self) -> None:
        self.barge_in_count += 1

    def duration_s(self, now: float | None = None) -> float:
        end = time.monotonic() if now is None else now
        return round(max(0.0, end - self.started_at), 2)

    def to_log_fields(self, now: float | None = None) -> dict[str, Any]:
        return {
            "room": self.room_name,
            "user_id": self.user_id,
            "turns_started": self.turns_started,
            "turns_completed": self.turns_completed,
            "turns_cancelled": self.turns_cancelled,
            "turns_failed": self.turns_failed,
            "barge_in_count": self.barge_in_count,
            "duration_s": self.duration_s(now),
        }


def _record_session_turn_outcome(
    session_telemetry: _SessionTelemetry,
    turn_telemetry: _TurnTelemetry,
) -> None:
    """根据轮次最终状态准确累加会话级成功/失败/取消计数。"""
    if turn_telemetry.status == "error":
        session_telemetry.record_turn_failed()
    elif turn_telemetry.status == "cancelled":
        session_telemetry.record_turn_cancelled()
    else:
        session_telemetry.record_turn_completed()


class _LiveKitVoiceTransportAdapter:
    """将 VoiceTurnPipeline 回调映射为 LiveKit AudioSource 音频流与可靠 DataChannel JSON 事件。"""

    def __init__(
        self,
        *,
        turn_id: int,
        send_json: Callable[[dict[str, Any]], Awaitable[None]],
        capture_pcm24k: Callable[[bytes], Awaitable[None]],
        clear_audio: Callable[[], None],
        telemetry: _TurnTelemetry | None = None,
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
        while len(self._pcm_remainder) >= _LIVEKIT_FRAME_BYTES:
            chunk = bytes(self._pcm_remainder[:_LIVEKIT_FRAME_BYTES])
            del self._pcm_remainder[:_LIVEKIT_FRAME_BYTES]
            await self._capture_pcm24k(chunk)
            if self._telemetry is not None:
                self._telemetry.mark_audio_published()

    async def flush_audio(self) -> None:
        if self._pcm_remainder:
            pad_len = _LIVEKIT_FRAME_BYTES - len(self._pcm_remainder)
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


def _build_webrtc_pipeline(
    *,
    voice_service: VoiceService,
    chat_service: ChatService,
) -> VoiceTurnPipeline:
    """构造与 WebSocket 语音流一致的实时断句编排管道。"""
    return VoiceTurnPipeline(
        voice_service=voice_service,
        chat_service=chat_service,
        splitter_factory=FastSentenceSplitter,
        stop_on_compliance_violation=True,
        stop_on_chat_error=True,
        default_error_code="VOICE_WEBRTC_ERROR",
    )


def _build_webrtc_turn_input(
    *,
    user_id: int,
    session_cfg: dict[str, Any],
    wav_bytes: bytes | None,
    text_override: str | None,
) -> tuple[VoiceTurnInput | None, tuple[str, str] | None]:
    """校验并转换会话配置为 VoiceTurnInput（与 ws_stream 保持同一字段与类型约束）。"""
    thread_raw = session_cfg.get("thread_id")
    if not thread_raw:
        return None, ("MISSING_THREAD", "缺少会话 ID")
    try:
        thread_uuid = UUID(str(thread_raw))
    except ValueError:
        return None, ("INVALID_THREAD", "会话 ID 格式无效")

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
        return None, ("INVALID_SESSION_CONFIG", "会话参数格式无效")

    raw_system_model = session_cfg.get("system_model_id")
    turn_input = VoiceTurnInput(
        user_id=user_id,
        thread_id=thread_uuid,
        asr_model_id=str(session_cfg.get("asr_model_id") or "local:sensevoice-small"),
        voice_id=voice_uuid,
        system_model_id=str(raw_system_model) if raw_system_model else None,
        speed=speed,
        kb_ids=kb_ids,
        models=models_map,
        audio_bytes=wav_bytes,
        text=text_override,
        stream_pcm=True,
        skip_tts=bool(session_cfg.get("client_tts")),
        max_tts_concurrency=4,
    )
    return turn_input, None


class LiveKitVoiceSessionManager:
    """管理当前进程内活跃的 LiveKit 语音房间 Agent 参与者任务。"""

    def __init__(self, *, max_rooms_per_user: int = _MAX_ROOMS_PER_USER) -> None:
        self._max_rooms_per_user = max(1, max_rooms_per_user)
        self._tasks: dict[str, asyncio.Task[None]] = {}
        self._user_rooms: dict[int, list[str]] = {}

    def get_status(self) -> dict[str, Any]:
        voice_cfg = settings.voice
        if not voice_cfg.livekit_enabled:
            return {"enabled": False, "url": None, "reason": "LIVEKIT_DISABLED"}
        if not voice_cfg.livekit_api_key or not settings.app_secret or not voice_cfg.livekit_public_url:
            return {"enabled": False, "url": None, "reason": "LIVEKIT_NOT_CONFIGURED"}
        if _try_import_livekit_rtc() is None:
            return {"enabled": False, "url": None, "reason": "LIVEKIT_SDK_MISSING"}
        return {
            "enabled": True,
            "url": voice_cfg.livekit_public_url,
            "reason": None,
        }

    def _detach_room(self, user_id: int, room_name: str) -> None:
        self._tasks.pop(room_name, None)
        rooms = self._user_rooms.get(user_id)
        if rooms is not None:
            with suppress(ValueError):
                rooms.remove(room_name)
            if not rooms:
                self._user_rooms.pop(user_id, None)

    async def _evict_excess_user_rooms(self, user_id: int) -> None:
        rooms = self._user_rooms.get(user_id)
        if not rooms:
            return
        # 先剔除已结束任务
        rooms[:] = [rn for rn in rooms if (t := self._tasks.get(rn)) is not None and not t.done()]
        while len(rooms) >= self._max_rooms_per_user:
            oldest_room = rooms.pop(0)
            old_task = self._tasks.pop(oldest_room, None)
            if old_task is not None and not old_task.done():
                logger.info(
                    "单用户 LiveKit 语音房间数达上限，清理最旧房间",
                    user_id=user_id,
                    evicted_room=oldest_room,
                    limit=self._max_rooms_per_user,
                )
                old_task.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await old_task
        if not rooms:
            self._user_rooms.pop(user_id, None)

    async def create_session(
        self,
        *,
        user_id: int,
        initial_cfg: dict[str, Any],
        voice_service: VoiceService,
        chat_service: ChatService,
        session_id: UUID | None = None,
        revocations: Any = None,
    ) -> dict[str, Any]:
        status = self.get_status()
        if not status["enabled"]:
            raise ApplicationError(
                f"LiveKit WebRTC 当前未就绪（{status['reason']}），请自动回退至 WebSocket 通道",
                status_code=503,
                code=str(status["reason"] or "LIVEKIT_UNAVAILABLE"),
            )

        await self._evict_excess_user_rooms(user_id)

        voice_cfg = settings.voice
        room_name = f"voice-{user_id}-{uuid4().hex[:12]}"
        user_identity = f"user-{user_id}"
        agent_identity = f"agent-{uuid4().hex[:8]}"

        user_token = build_livekit_token(
            api_key=voice_cfg.livekit_api_key,
            api_secret=settings.app_secret,
            identity=user_identity,
            room_name=room_name,
            name=f"user-{user_id}",
        )
        agent_token = build_livekit_token(
            api_key=voice_cfg.livekit_api_key,
            api_secret=settings.app_secret,
            identity=agent_identity,
            room_name=room_name,
            name="Universal Agent",
        )

        ready_event = asyncio.Event()
        startup_error: list[str] = []

        task = asyncio.create_task(
            self._run_agent_room(
                room_name=room_name,
                agent_token=agent_token,
                user_id=user_id,
                user_identity=user_identity,
                initial_cfg=dict(initial_cfg),
                voice_service=voice_service,
                chat_service=chat_service,
                ready_event=ready_event,
                startup_error=startup_error,
                session_id=session_id,
                revocations=revocations,
            ),
            name=f"livekit-voice-{room_name}",
        )
        self._tasks[room_name] = task
        self._user_rooms.setdefault(user_id, []).append(room_name)
        task.add_done_callback(lambda _t, uid=user_id, rn=room_name: self._detach_room(uid, rn))

        try:
            await asyncio.wait_for(ready_event.wait(), timeout=6.0)
        except TimeoutError as exc:
            task.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await task
            raise ApplicationError(
                "连接 LiveKit 媒体服务器超时，请回退至 WebSocket 通道",
                status_code=503,
                code="LIVEKIT_CONNECT_TIMEOUT",
            ) from exc

        if startup_error:
            raise ApplicationError(
                f"LiveKit 媒体通道初始化失败：{startup_error[0]}",
                status_code=503,
                code="LIVEKIT_CONNECT_FAILED",
            )

        return {
            "url": voice_cfg.livekit_public_url,
            "room": room_name,
            "token": user_token,
            "identity": user_identity,
        }

    async def close_all(self) -> None:
        tasks = list(self._tasks.values())
        for task in tasks:
            task.cancel()
        for task in tasks:
            with suppress(asyncio.CancelledError, Exception):
                await task
        self._tasks.clear()
        self._user_rooms.clear()

    async def _run_agent_room(
        self,
        *,
        room_name: str,
        agent_token: str,
        user_id: int,
        user_identity: str,
        initial_cfg: dict[str, Any],
        voice_service: VoiceService,
        chat_service: ChatService,
        ready_event: asyncio.Event,
        startup_error: list[str],
        session_id: UUID | None = None,
        revocations: Any = None,
    ) -> None:
        rtc = _try_import_livekit_rtc()
        if rtc is None:
            startup_error.append("livekit.rtc 未安装")
            ready_event.set()
            return

        room = rtc.Room()
        audio_source = rtc.AudioSource(_LIVEKIT_OUT_SAMPLE_RATE, _LIVEKIT_OUT_CHANNELS)
        local_track = rtc.LocalAudioTrack.create_audio_track("agent-voice", audio_source)

        default_system_model = (
            None if initial_cfg.get("voice_id") else "local:edge-tts:zh-CN-XiaoxiaoNeural"
        )
        session_cfg: dict[str, Any] = {
            "thread_id": initial_cfg.get("thread_id"),
            "asr_model_id": initial_cfg.get("asr_model_id") or "local:sensevoice-small",
            "voice_id": initial_cfg.get("voice_id"),
            "system_model_id": initial_cfg.get("system_model_id") or default_system_model,
            "speed": float(initial_cfg.get("speed") or 1.0),
            "kb_ids": list(initial_cfg.get("kb_ids") or []),
            "models": dict(initial_cfg.get("models") or {}),
            "stream_pcm": True,
            "client_tts": bool(initial_cfg.get("client_tts")),
        }
        pipeline = _build_webrtc_pipeline(
            voice_service=voice_service,
            chat_service=chat_service,
        )

        server_vad = _ServerVadSegmenter()
        active_turn_task: asyncio.Task[None] | None = None
        turn_lock = asyncio.Lock()
        turn_counter = 0
        stop_event = asyncio.Event()
        audio_stream_tasks: set[asyncio.Task[None]] = set()
        room_started_at = time.monotonic()
        last_activity = [room_started_at]
        session_telemetry = _SessionTelemetry(
            room_name=room_name,
            user_id=user_id,
            started_at=room_started_at,
        )

        async def send_json(payload: dict[str, Any]) -> None:
            raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            with suppress(Exception):
                await room.local_participant.publish_data(raw, reliable=True)

        async def capture_pcm24k(chunk: bytes) -> None:
            frame = rtc.AudioFrame(
                data=chunk,
                sample_rate=_LIVEKIT_OUT_SAMPLE_RATE,
                num_channels=_LIVEKIT_OUT_CHANNELS,
                samples_per_channel=len(chunk) // 2,
            )
            await audio_source.capture_frame(frame)

        def clear_audio() -> None:
            with suppress(Exception):
                audio_source.clear_queue()

        async def cancel_active_turn() -> None:
            nonlocal active_turn_task
            async with turn_lock:
                task_to_cancel = active_turn_task
                active_turn_task = None
                if task_to_cancel is not None and not task_to_cancel.done():
                    task_to_cancel.cancel()
                    with suppress(asyncio.CancelledError, Exception):
                        await task_to_cancel
                clear_audio()

        async def start_new_turn(
            wav_bytes: bytes | None,
            text_override: str | None,
            *,
            trigger: str,
            triggered_at: float,
        ) -> None:
            nonlocal active_turn_task
            try:
                await enforce_rate_limit("voice-webrtc-turn", str(user_id), settings.redis.runs_per_minute)
            except ApplicationError as exc:
                await send_json({"type": "error", "code": exc.code, "message": exc.message})
                return
            async with turn_lock:
                task_to_cancel = active_turn_task
                active_turn_task = None
                if task_to_cancel is not None and not task_to_cancel.done():
                    task_to_cancel.cancel()
                    with suppress(asyncio.CancelledError, Exception):
                        await task_to_cancel
                clear_audio()
                active_turn_task = asyncio.create_task(
                    run_turn(
                        wav_bytes,
                        text_override,
                        trigger=trigger,
                        triggered_at=triggered_at,
                    )
                )

        async def run_turn(
            wav_bytes: bytes | None,
            text_override: str | None,
            *,
            trigger: str = "vad_speech_end",
            triggered_at: float | None = None,
        ) -> None:
            nonlocal turn_counter
            turn_counter += 1
            current_turn_id = turn_counter
            now = time.monotonic()
            last_activity[0] = now
            session_telemetry.record_turn_start()
            turn_telemetry = _TurnTelemetry(
                turn_id=current_turn_id,
                trigger=trigger,
                started_at=now if triggered_at is None else triggered_at,
            )

            turn_input, err = _build_webrtc_turn_input(
                user_id=user_id,
                session_cfg=session_cfg,
                wav_bytes=wav_bytes,
                text_override=text_override,
            )
            if err is not None or turn_input is None:
                turn_telemetry.mark_done("error")
                session_telemetry.record_turn_failed()
                code, message = err or ("INVALID_PARAM", "语音会话参数无效")
                await send_json({"type": "error", "code": code, "message": message})
                await send_json({"type": "done", "turn_id": current_turn_id, "status": "error"})
                return

            await send_json({"type": "turn_start", "turn_id": current_turn_id})
            adapter = _LiveKitVoiceTransportAdapter(
                turn_id=current_turn_id,
                send_json=send_json,
                capture_pcm24k=capture_pcm24k,
                clear_audio=clear_audio,
                telemetry=turn_telemetry,
            )
            try:
                await pipeline.execute(turn_input, adapter)
                if turn_telemetry.completed_at is None:
                    turn_telemetry.mark_done("completed")
                _record_session_turn_outcome(session_telemetry, turn_telemetry)
                logger.info(
                    "LiveKit 语音轮次 QoS 统计",
                    room=room_name,
                    user_id=user_id,
                    **turn_telemetry.to_log_fields(),
                )
            except asyncio.CancelledError:
                turn_telemetry.mark_done("cancelled")
                session_telemetry.record_turn_cancelled()
                logger.info(
                    "LiveKit 语音轮次已取消",
                    room=room_name,
                    user_id=user_id,
                    **turn_telemetry.to_log_fields(),
                )
                raise
            except Exception as exc:  # noqa: BLE001
                turn_telemetry.mark_done("error")
                session_telemetry.record_turn_failed()
                logger.exception(
                    "LiveKit 语音轮次执行失败",
                    room=room_name,
                    user_id=user_id,
                    **turn_telemetry.to_log_fields(),
                )
                await send_json({
                    "type": "error",
                    "code": "VOICE_WEBRTC_ERROR",
                    "message": "语音处理暂时异常，请稍后重试",
                })
                await send_json({"type": "done", "turn_id": current_turn_id, "status": "error"})

        async def consume_remote_audio(track: Any) -> None:
            nonlocal active_turn_task
            stream = rtc.AudioStream(track, sample_rate=16_000, num_channels=1)
            try:
                async for frame_event in stream:
                    frame = frame_event.frame
                    raw = bytes(frame.data)
                    if not raw:
                        continue
                    last_activity[0] = time.monotonic()
                    ai_active = active_turn_task is not None and not active_turn_task.done()
                    vad_res = server_vad.feed(raw, ai_active=ai_active)
                    if vad_res.speech_started:
                        if vad_res.barge_in:
                            session_telemetry.record_barge_in()
                            await cancel_active_turn()
                            await send_json({"type": "audio_abort", "turn_id": turn_counter})
                        await send_json({
                            "type": "vad_state",
                            "speaking": True,
                            "amplitude": round(vad_res.amplitude, 3),
                        })
                    if vad_res.speech_ended:
                        await send_json({
                            "type": "vad_state",
                            "speaking": False,
                            "amplitude": round(vad_res.amplitude, 3),
                        })
                    if vad_res.utterance_wav:
                        await start_new_turn(
                            vad_res.utterance_wav,
                            None,
                            trigger="vad_speech_end",
                            triggered_at=time.monotonic(),
                        )
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001
                logger.debug("LiveKit 远端音频流结束", room=room_name, error=str(exc))
            finally:
                with suppress(Exception):
                    await stream.aclose()

        @room.on("track_subscribed")
        def _on_track_subscribed(track: Any, publication: Any, participant: Any) -> None:
            del publication
            if getattr(participant, "identity", None) != user_identity:
                return
            if getattr(track, "kind", None) == rtc.TrackKind.KIND_AUDIO:
                t = asyncio.create_task(consume_remote_audio(track))
                audio_stream_tasks.add(t)
                t.add_done_callback(audio_stream_tasks.discard)

        @room.on("participant_disconnected")
        def _on_participant_disconnected(participant: Any) -> None:
            if getattr(participant, "identity", None) == user_identity:
                stop_event.set()

        @room.on("disconnected")
        def _on_disconnected() -> None:
            stop_event.set()

        async def _dispatch_cmd(data: dict[str, Any]) -> None:
            nonlocal active_turn_task
            cmd = data.get("type")
            if cmd == "ping":
                await send_json({"type": "pong"})
            elif cmd == "session_start":
                for key in (
                    "thread_id",
                    "asr_model_id",
                    "voice_id",
                    "system_model_id",
                    "speed",
                    "kb_ids",
                    "models",
                    "client_tts",
                ):
                    if key in data:
                        session_cfg[key] = data[key]
                if data.get("voice_id") and "system_model_id" not in data:
                    session_cfg["system_model_id"] = None
                elif data.get("system_model_id") and "voice_id" not in data:
                    session_cfg["voice_id"] = None
                await send_json({"type": "session_ready", "thread_id": session_cfg.get("thread_id")})
            elif cmd == "speech_start":
                # 服务端实时 VAD 已持续维护 200ms 预滚缓冲，此处仅保活不清空正在录制的语音
                pass
            elif cmd == "interrupt":
                server_vad.reset()
                await cancel_active_turn()
                await send_json({"type": "audio_abort", "turn_id": turn_counter})
            elif cmd == "speech_end":
                wav_bytes = server_vad.force_flush()
                if not wav_bytes:
                    return
                triggered_at = time.monotonic()
                await send_json({"type": "vad_state", "speaking": False, "amplitude": 0.0})
                await start_new_turn(
                    wav_bytes,
                    None,
                    trigger="client_speech_end",
                    triggered_at=triggered_at,
                )
            elif cmd == "text_turn":
                text = str(data.get("text") or "").strip()
                if not text:
                    return
                triggered_at = time.monotonic()
                server_vad.reset()
                await start_new_turn(
                    None,
                    text,
                    trigger="text_turn",
                    triggered_at=triggered_at,
                )

        cmd_queue = _RoomCommandQueue(room_name=room_name, handler=_dispatch_cmd)

        @room.on("data_received")
        def _on_data_received(packet: Any) -> None:
            raw = getattr(packet, "data", b"")
            if not raw:
                return
            try:
                data = json.loads(bytes(raw).decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError):
                return
            if not isinstance(data, dict):
                return
            last_activity[0] = time.monotonic()
            cmd_queue.enqueue(data)

        revocation_task: asyncio.Task[None] | None = None

        async def _watch_revocation() -> None:
            if session_id is None or revocations is None:
                return
            identity = AccessIdentity(user_id=user_id, sid=session_id)
            with revocations.subscribe(session_id) as revoked:
                await _wait_for_revocation(identity, revoked)
            logger.info("检测到登录会话吊销，断开 LiveKit 语音房间", room=room_name, user_id=user_id)
            await send_json({
                "type": "error",
                "code": "SESSION_REVOKED",
                "message": "登录会话已失效，请重新登录",
            })
            stop_event.set()

        try:
            cmd_queue.start()
            await room.connect(settings.voice.livekit_url, agent_token)
            await room.local_participant.publish_track(local_track)
            if session_id is not None and revocations is not None:
                revocation_task = asyncio.create_task(
                    _watch_revocation(),
                    name=f"livekit-revoke-{room_name}",
                )
            logger.info("LiveKit 语音房间 Agent 已就绪", room=room_name, user_id=user_id)
            ready_event.set()

            while not stop_event.is_set():
                if time.monotonic() - last_activity[0] > _ROOM_IDLE_TIMEOUT_SECONDS:
                    logger.info("LiveKit 语音房间空闲超时自动关闭", room=room_name)
                    break
                try:
                    await asyncio.wait_for(stop_event.wait(), timeout=15.0)
                except TimeoutError:
                    continue
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.warning("LiveKit 语音房间运行异常", room=room_name, error=str(exc))
            if not ready_event.is_set():
                startup_error.append(str(exc))
                ready_event.set()
        finally:
            if revocation_task is not None and not revocation_task.done():
                revocation_task.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await revocation_task
            await cmd_queue.close()
            await cancel_active_turn()
            for t in list(audio_stream_tasks):
                t.cancel()
            for t in list(audio_stream_tasks):
                with suppress(asyncio.CancelledError, Exception):
                    await t
            with suppress(Exception):
                await room.disconnect()
            logger.info("LiveKit 语音房间 Agent 已断开清理", **session_telemetry.to_log_fields())


_session_manager = LiveKitVoiceSessionManager()


def get_livekit_session_manager() -> LiveKitVoiceSessionManager:
    return _session_manager
