"""LiveKit WebRTC 实时语音房间会话管理与结构化 Agent 参与者会话（LiveKitRoomSession）。

与 `/api/voice/ws` 共用同一套 `VoiceTurnPipeline`（ASR → LLM → TTS / 端侧 client_tts）
与 `session_config` 配置校验，VAD、遥测与传输层已拆分为独立内聚模块：
- `webrtc_vad.py`：`ServerVadSegmenter` / `ServerVadResult`
- `webrtc_telemetry.py`：`TurnTelemetry` / `SessionTelemetry`
- `webrtc_transport.py`：`build_livekit_token` / `RoomCommandQueue` / `LiveKitVoiceTransportAdapter`
"""

from __future__ import annotations

import asyncio
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from contextlib import suppress
import json
import time
from typing import Any
from uuid import UUID, uuid4

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.redis import enforce_rate_limit
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import _wait_for_revocation
from app.modules.runs.service import ChatService

from app.infra.speech import (
    LOCAL_ASR_SENSEVOICE_ID,
    LOCAL_ASR_STREAMING_ZIPFORMER_ID,
    StreamingZipformerSession,
    open_streaming_zipformer_session,
)

from .pipeline import VoiceTurnInput, WebRtcStreamingPipeline
from .service import VoiceService
from .session_config import (
    apply_session_start_payload,
    build_initial_session_config,
    build_voice_turn_input,
)
from .webrtc_telemetry import (
    SessionTelemetry,
    TurnTelemetry,
    _SessionTelemetry,
    _TurnTelemetry,
    _record_session_turn_outcome,
    record_session_turn_outcome,
)
from .webrtc_transport import (
    DATA_CMD_QUEUE_MAXSIZE,
    LIVEKIT_FRAME_BYTES,
    LIVEKIT_FRAME_SAMPLES,
    LIVEKIT_OUT_CHANNELS,
    LIVEKIT_OUT_SAMPLE_RATE,
    LiveKitVoiceTransportAdapter,
    RoomCommandQueue,
    _DATA_CMD_QUEUE_MAXSIZE,
    _LIVEKIT_FRAME_BYTES,
    _LIVEKIT_FRAME_SAMPLES,
    _LIVEKIT_OUT_CHANNELS,
    _LIVEKIT_OUT_SAMPLE_RATE,
    _LiveKitVoiceTransportAdapter,
    _RoomCommandQueue,
    build_livekit_token,
)
from .webrtc_vad import (
    ServerVadResult,
    ServerVadSegmenter,
    _ServerVadResult,
    _ServerVadSegmenter,
)

logger = get_logger(__name__)

_ROOM_IDLE_TIMEOUT_SECONDS = 600.0
_MAX_ROOMS_PER_USER = 3

__all__ = [
    "DATA_CMD_QUEUE_MAXSIZE",
    "LIVEKIT_FRAME_BYTES",
    "LIVEKIT_FRAME_SAMPLES",
    "LIVEKIT_OUT_CHANNELS",
    "LIVEKIT_OUT_SAMPLE_RATE",
    "LiveKitRoomSession",
    "LiveKitVoiceSessionManager",
    "LiveKitVoiceTransportAdapter",
    "RoomCommandQueue",
    "ServerVadResult",
    "ServerVadSegmenter",
    "SessionTelemetry",
    "TurnTelemetry",
    "_DATA_CMD_QUEUE_MAXSIZE",
    "_LIVEKIT_FRAME_BYTES",
    "_LIVEKIT_FRAME_SAMPLES",
    "_LIVEKIT_OUT_CHANNELS",
    "_LIVEKIT_OUT_SAMPLE_RATE",
    "_LiveKitVoiceTransportAdapter",
    "_RoomCommandQueue",
    "_ServerVadResult",
    "_ServerVadSegmenter",
    "_SessionTelemetry",
    "_TurnTelemetry",
    "_build_webrtc_pipeline",
    "_build_webrtc_turn_input",
    "_record_session_turn_outcome",
    "_try_import_livekit_rtc",
    "build_livekit_token",
    "get_livekit_session_manager",
    "record_session_turn_outcome",
]


def _try_import_livekit_rtc() -> Any | None:
    try:
        import livekit.rtc as rtc  # type: ignore[import-not-found]
        return rtc
    except Exception:  # noqa: BLE001
        return None


def _build_webrtc_pipeline(
    *,
    voice_service: VoiceService,
    chat_service: ChatService,
) -> WebRtcStreamingPipeline:
    """构造 LiveKit WebRTC 全流式语音管线（共享 VoiceTurnPipeline，配置极速切句与 20ms PCM 解码策略）。"""
    return WebRtcStreamingPipeline(
        voice_service=voice_service,
        chat_service=chat_service,
    )


def _build_webrtc_turn_input(
    *,
    user_id: int,
    session_cfg: dict[str, Any],
    wav_bytes: bytes | None,
    text_override: str | None,
) -> tuple[VoiceTurnInput | None, tuple[str, str] | None]:
    """校验并转换会话配置为 VoiceTurnInput（委托统一 session_config，强制 24kHz PCM 流式输出）。"""
    return build_voice_turn_input(
        user_id=user_id,
        session_cfg=session_cfg,
        wav_bytes=wav_bytes,
        text_override=text_override,
        force_stream_pcm=True,
    )


class LiveKitRoomSession:
    """单个 LiveKit 语音房间的服务端 Agent 参与者会话生命周期控制器。"""

    def __init__(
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
        rtc_loader: Callable[[], Any | None] | None = None,
    ) -> None:
        self._room_name = room_name
        self._agent_token = agent_token
        self._user_id = user_id
        self._user_identity = user_identity
        self._session_cfg = build_initial_session_config(initial_cfg, stream_pcm=True)
        self._normalize_two_pass_asr_cfg()
        self._voice_service = voice_service
        self._pipeline = _build_webrtc_pipeline(
            voice_service=voice_service,
            chat_service=chat_service,
        )
        self._ready_event = ready_event
        self._startup_error = startup_error
        self._session_id = session_id
        self._revocations = revocations
        self._rtc_loader = rtc_loader or _try_import_livekit_rtc

        self._rtc: Any = None
        self._room: Any = None
        self._audio_source: Any = None
        self._server_vad = ServerVadSegmenter()
        # 会话级单线程执行器：将 Silero VAD 推理移出主事件循环，同时严格保证音频帧 FIFO 顺序与状态机线程安全
        self._vad_executor = ThreadPoolExecutor(
            max_workers=1,
            thread_name_prefix=f"vad-{room_name[:12]}",
        )
        self._streaming_asr: StreamingZipformerSession | None = None
        self._streaming_asr_batch = bytearray()
        self._streaming_asr_last_partial = ""
        self._active_turn_task: asyncio.Task[None] | None = None
        self._turn_lock = asyncio.Lock()
        self._turn_counter = 0
        self._stop_event = asyncio.Event()
        self._audio_stream_tasks: set[asyncio.Task[None]] = set()
        self._revocation_task: asyncio.Task[None] | None = None
        self._prewarm_task: asyncio.Task[None] | None = None

        started_at = time.monotonic()
        self._last_activity = started_at
        self._session_telemetry = SessionTelemetry(
            room_name=room_name,
            user_id=user_id,
            started_at=started_at,
        )
        self._cmd_queue = RoomCommandQueue(room_name=room_name, handler=self._dispatch_cmd)

    async def _run_vad(self, fn: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
        loop = asyncio.get_running_loop()
        return await loop.run_in_executor(self._vad_executor, lambda: fn(*args, **kwargs))

    async def _send_json(self, payload: dict[str, Any]) -> None:
        raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        try:
            await self._room.local_participant.publish_data(raw, reliable=True)
        except Exception as exc:  # noqa: BLE001
            logger.debug(
                "LiveKit 数据通道发送失败",
                room=self._room_name,
                msg_type=payload.get("type"),
                error=str(exc),
            )

    async def _capture_pcm24k(self, chunk: bytes) -> None:
        frame = self._rtc.AudioFrame(
            data=chunk,
            sample_rate=LIVEKIT_OUT_SAMPLE_RATE,
            num_channels=LIVEKIT_OUT_CHANNELS,
            samples_per_channel=len(chunk) // 2,
        )
        await self._audio_source.capture_frame(frame)

    def _clear_audio(self) -> None:
        try:
            self._audio_source.clear_queue()
        except Exception as exc:  # noqa: BLE001
            logger.debug("LiveKit 清空音频输出队列失败", room=self._room_name, error=str(exc))

    async def _cancel_active_turn(self) -> None:
        async with self._turn_lock:
            task_to_cancel = self._active_turn_task
            self._active_turn_task = None
            if task_to_cancel is not None and not task_to_cancel.done():
                task_to_cancel.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await task_to_cancel
            self._clear_audio()

    async def _start_new_turn(
        self,
        wav_bytes: bytes | None,
        text_override: str | None,
        *,
        trigger: str,
        triggered_at: float,
    ) -> None:
        try:
            await enforce_rate_limit("voice-webrtc-turn", str(self._user_id), settings.redis.runs_per_minute)
        except ApplicationError as exc:
            await self._send_json({"type": "error", "code": exc.code, "message": exc.message})
            return

        async with self._turn_lock:
            task_to_cancel = self._active_turn_task
            self._active_turn_task = None
            if task_to_cancel is not None and not task_to_cancel.done():
                task_to_cancel.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await task_to_cancel
            self._clear_audio()
            self._active_turn_task = asyncio.create_task(
                self._run_turn(
                    wav_bytes,
                    text_override,
                    trigger=trigger,
                    triggered_at=triggered_at,
                )
            )

    async def _run_turn(
        self,
        wav_bytes: bytes | None,
        text_override: str | None,
        *,
        trigger: str = "vad_speech_end",
        triggered_at: float | None = None,
    ) -> None:
        self._turn_counter += 1
        current_turn_id = self._turn_counter
        now = time.monotonic()
        self._last_activity = now
        self._session_telemetry.record_turn_start()
        turn_telemetry = TurnTelemetry(
            turn_id=current_turn_id,
            trigger=trigger,
            started_at=now if triggered_at is None else triggered_at,
        )

        turn_input, err = _build_webrtc_turn_input(
            user_id=self._user_id,
            session_cfg=self._session_cfg,
            wav_bytes=wav_bytes,
            text_override=text_override,
        )
        if err is not None or turn_input is None:
            turn_telemetry.mark_done("error")
            self._session_telemetry.record_turn_failed()
            code, message = err or ("INVALID_PARAM", "语音会话参数无效")
            await self._send_json({"type": "error", "code": code, "message": message})
            await self._send_json({"type": "done", "turn_id": current_turn_id, "status": "error"})
            return

        await self._send_json({"type": "turn_start", "turn_id": current_turn_id})
        adapter = LiveKitVoiceTransportAdapter(
            turn_id=current_turn_id,
            send_json=self._send_json,
            capture_pcm24k=self._capture_pcm24k,
            clear_audio=self._clear_audio,
            telemetry=turn_telemetry,
        )
        try:
            await self._pipeline.execute(turn_input, adapter)
            if turn_telemetry.completed_at is None:
                turn_telemetry.mark_done("completed")
            record_session_turn_outcome(self._session_telemetry, turn_telemetry)
            logger.info(
                "LiveKit 语音轮次 QoS 统计",
                room=self._room_name,
                user_id=self._user_id,
                **turn_telemetry.to_log_fields(),
            )
        except asyncio.CancelledError:
            turn_telemetry.mark_done("cancelled")
            self._session_telemetry.record_turn_cancelled()
            logger.info(
                "LiveKit 语音轮次已取消",
                room=self._room_name,
                user_id=self._user_id,
                **turn_telemetry.to_log_fields(),
            )
            raise
        except Exception:  # noqa: BLE001
            turn_telemetry.mark_done("error")
            self._session_telemetry.record_turn_failed()
            logger.exception(
                "LiveKit 语音轮次执行失败",
                room=self._room_name,
                user_id=self._user_id,
                **turn_telemetry.to_log_fields(),
            )
            await self._send_json({
                "type": "error",
                "code": "VOICE_WEBRTC_ERROR",
                "message": "语音处理暂时异常，请稍后重试",
            })
            await self._send_json({"type": "done", "turn_id": current_turn_id, "status": "error"})

    def _normalize_two_pass_asr_cfg(self) -> None:
        """Two-Pass 强约束：句尾 Pass-2 严禁把低准度流式 Zipformer 文本喂给 LLM，统一收口到 SenseVoiceSmall。"""
        asr_id = str(self._session_cfg.get("asr_model_id") or "").strip()
        if not asr_id or asr_id == LOCAL_ASR_STREAMING_ZIPFORMER_ID:
            self._session_cfg["asr_model_id"] = LOCAL_ASR_SENSEVOICE_ID

    def _is_client_asr(self) -> bool:
        return bool(self._session_cfg.get("client_asr"))

    def _should_use_two_pass_preview(self) -> bool:
        """Pass-1 实时预览字幕开关：只要非端侧 ASR 且流式 Zipformer 已就绪即启用，仅用于推送 transcript_partial。"""
        return not self._is_client_asr() and self._streaming_asr is not None

    def _reset_streaming_asr(self) -> None:
        self._streaming_asr_batch.clear()
        self._streaming_asr_last_partial = ""
        if self._streaming_asr is not None:
            self._streaming_asr.reset()

    async def _flush_streaming_asr_batch(self) -> None:
        if self._streaming_asr is None or not self._streaming_asr_batch:
            return
        chunk = bytes(self._streaming_asr_batch)
        self._streaming_asr_batch.clear()
        partial = await asyncio.to_thread(self._streaming_asr.feed_pcm16, chunk)
        if partial and partial != self._streaming_asr_last_partial:
            self._streaming_asr_last_partial = partial
            await self._send_json({"type": "transcript_partial", "text": partial})

    async def _consume_remote_audio(self, track: Any) -> None:
        stream = self._rtc.AudioStream(track, sample_rate=16_000, num_channels=1)
        # 60ms @ 16kHz s16le mono = 1920 bytes，兼顾实时增量解码与线程切换开销
        asr_batch_bytes = 1920
        try:
            async for frame_event in stream:
                frame = frame_event.frame
                raw = bytes(frame.data)
                if not raw:
                    continue
                self._last_activity = time.monotonic()
                if self._is_client_asr():
                    continue
                ai_active = self._active_turn_task is not None and not self._active_turn_task.done()
                vad_res = await self._run_vad(self._server_vad.feed, raw, ai_active=ai_active)
                use_preview = self._should_use_two_pass_preview()

                if vad_res.speech_started:
                    if vad_res.barge_in:
                        self._session_telemetry.record_barge_in()
                        await self._cancel_active_turn()
                        await self._send_json({"type": "audio_abort", "turn_id": self._turn_counter})
                    if use_preview:
                        self._reset_streaming_asr()
                        if vad_res.pre_roll_pcm:
                            self._streaming_asr_batch.extend(vad_res.pre_roll_pcm)
                            await self._flush_streaming_asr_batch()
                    await self._send_json({
                        "type": "vad_state",
                        "speaking": True,
                        "amplitude": round(vad_res.amplitude, 3),
                    })
                elif self._server_vad.in_speech and use_preview:
                    self._streaming_asr_batch.extend(raw)
                    if len(self._streaming_asr_batch) >= asr_batch_bytes:
                        await self._flush_streaming_asr_batch()

                if vad_res.speech_ended:
                    await self._send_json({
                        "type": "vad_state",
                        "speaking": False,
                        "amplitude": round(vad_res.amplitude, 3),
                    })
                    # Two-Pass: 丢弃 Pass-1 流式预览状态，句尾始终以完整音频交由 Pass-2 高精度 ASR（SenseVoiceSmall）送 LLM
                    self._reset_streaming_asr()
                    if vad_res.utterance_wav:
                        await self._start_new_turn(
                            vad_res.utterance_wav,
                            None,
                            trigger="vad_speech_end",
                            triggered_at=time.monotonic(),
                        )
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.debug("LiveKit 远端音频流结束", room=self._room_name, error=str(exc))
        finally:
            self._reset_streaming_asr()
            try:
                await stream.aclose()
            except Exception as exc:  # noqa: BLE001
                logger.debug("关闭 LiveKit 远端音频流失败", room=self._room_name, error=str(exc))

    async def _dispatch_cmd(self, data: dict[str, Any]) -> None:
        cmd = data.get("type")
        if cmd == "ping":
            await self._send_json({"type": "pong"})
        elif cmd == "session_start":
            apply_session_start_payload(self._session_cfg, data, allow_stream_pcm=False)
            self._normalize_two_pass_asr_cfg()
            await self._send_json({"type": "session_ready", "thread_id": self._session_cfg.get("thread_id")})
        elif cmd == "speech_start":
            # 服务端实时 VAD 已持续维护 200ms 预滚缓冲，此处仅保活不清空正在录制的语音
            pass
        elif cmd == "interrupt":
            await self._run_vad(self._server_vad.reset)
            self._reset_streaming_asr()
            await self._cancel_active_turn()
            await self._send_json({"type": "audio_abort", "turn_id": self._turn_counter})
        elif cmd == "speech_end":
            if self._is_client_asr():
                return
            wav_bytes = await self._run_vad(self._server_vad.force_flush)
            self._reset_streaming_asr()
            if not wav_bytes:
                return
            triggered_at = time.monotonic()
            await self._send_json({"type": "vad_state", "speaking": False, "amplitude": 0.0})
            await self._start_new_turn(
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
            await self._run_vad(self._server_vad.reset)
            await self._start_new_turn(
                None,
                text,
                trigger="text_turn",
                triggered_at=triggered_at,
            )

    def _bind_room_events(self) -> None:
        @self._room.on("track_subscribed")
        def _on_track_subscribed(track: Any, publication: Any, participant: Any) -> None:
            del publication
            if getattr(participant, "identity", None) != self._user_identity:
                return
            if getattr(track, "kind", None) == self._rtc.TrackKind.KIND_AUDIO:
                if self._is_client_asr():
                    return
                task = asyncio.create_task(self._consume_remote_audio(track))
                self._audio_stream_tasks.add(task)
                task.add_done_callback(self._audio_stream_tasks.discard)

        @self._room.on("participant_disconnected")
        def _on_participant_disconnected(participant: Any) -> None:
            if getattr(participant, "identity", None) == self._user_identity:
                self._stop_event.set()

        @self._room.on("disconnected")
        def _on_disconnected() -> None:
            self._stop_event.set()

        @self._room.on("data_received")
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
            self._last_activity = time.monotonic()
            self._cmd_queue.enqueue(data)

    async def _watch_revocation(self) -> None:
        if self._session_id is None or self._revocations is None:
            return
        identity = AccessIdentity(user_id=self._user_id, sid=self._session_id)
        with self._revocations.subscribe(self._session_id) as revoked:
            await _wait_for_revocation(identity, revoked)
        logger.info("检测到登录会话吊销，断开 LiveKit 语音房间", room=self._room_name, user_id=self._user_id)
        await self._send_json({
            "type": "error",
            "code": "SESSION_REVOKED",
            "message": "登录会话已失效，请重新登录",
        })
        self._stop_event.set()

    async def _prewarm_session_models(self) -> None:
        try:
            if not self._is_client_asr():
                asr_id = str(self._session_cfg.get("asr_model_id") or "").strip()
                if not asr_id or asr_id == LOCAL_ASR_SENSEVOICE_ID:
                    from app.infra.speech.providers.sherpa_onnx import _load_sensevoice_recognizer
                    await asyncio.to_thread(
                        _load_sensevoice_recognizer,
                        settings.voice.sensevoice_path,
                        settings.voice.num_threads,
                    )
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.warning("LiveKit 会话预热 SenseVoice ASR 失败", room=self._room_name, error=str(exc))

        try:
            raw_vid = self._session_cfg.get("voice_id")
            if raw_vid and not self._session_cfg.get("client_tts"):
                await self._voice_service.prewarm_voice(self._user_id, UUID(str(raw_vid)))
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.warning("LiveKit 会话预热音色权重失败", room=self._room_name, error=str(exc))

    async def _cleanup(self) -> None:
        if self._prewarm_task is not None and not self._prewarm_task.done():
            self._prewarm_task.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await self._prewarm_task
        self._prewarm_task = None
        if self._revocation_task is not None and not self._revocation_task.done():
            self._revocation_task.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await self._revocation_task
        self._revocation_task = None
        await self._cmd_queue.close()
        await self._cancel_active_turn()
        for task in list(self._audio_stream_tasks):
            task.cancel()
        for task in list(self._audio_stream_tasks):
            with suppress(asyncio.CancelledError, Exception):
                await task
        self._vad_executor.shutdown(wait=False, cancel_futures=True)
        if self._room is not None:
            try:
                await self._room.disconnect()
            except Exception as exc:  # noqa: BLE001
                logger.debug("LiveKit 断开房间连接失败", room=self._room_name, error=str(exc))
        logger.info("LiveKit 语音房间 Agent 已断开清理", **self._session_telemetry.to_log_fields())

    async def run(self) -> None:
        rtc = self._rtc_loader()
        if rtc is None:
            self._startup_error.append("livekit.rtc 未安装")
            self._ready_event.set()
            return

        self._rtc = rtc
        self._room = rtc.Room()
        self._audio_source = rtc.AudioSource(LIVEKIT_OUT_SAMPLE_RATE, LIVEKIT_OUT_CHANNELS)
        local_track = rtc.LocalAudioTrack.create_audio_track("agent-voice", self._audio_source)
        self._bind_room_events()

        if not self._is_client_asr():
            try:
                self._streaming_asr = await asyncio.to_thread(
                    open_streaming_zipformer_session,
                    settings.voice.streaming_asr_path,
                    num_threads=settings.voice.num_threads,
                )
            except Exception as exc:  # noqa: BLE001
                logger.warning("初始化 Pass-1 实时预览 Zipformer 失败，将仅使用 Pass-2 高精度 ASR", error=str(exc))
                self._streaming_asr = None

        try:
            self._cmd_queue.start()
            await self._room.connect(settings.voice.livekit_url, self._agent_token)
            await self._room.local_participant.publish_track(local_track)
            if self._session_id is not None and self._revocations is not None:
                self._revocation_task = asyncio.create_task(
                    self._watch_revocation(),
                    name=f"livekit-revoke-{self._room_name}",
                )
            logger.info("LiveKit 语音房间 Agent 已就绪", room=self._room_name, user_id=self._user_id, client_asr=self._is_client_asr(), vad_engine=self._server_vad.engine, two_pass_preview=self._streaming_asr is not None)
            self._ready_event.set()
            self._prewarm_task = asyncio.create_task(
                self._prewarm_session_models(),
                name=f"livekit-prewarm-{self._room_name}",
            )

            while not self._stop_event.is_set():
                if time.monotonic() - self._last_activity > _ROOM_IDLE_TIMEOUT_SECONDS:
                    logger.info("LiveKit 语音房间空闲超时自动关闭", room=self._room_name)
                    break
                try:
                    await asyncio.wait_for(self._stop_event.wait(), timeout=15.0)
                except TimeoutError:
                    continue
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.warning("LiveKit 语音房间运行异常", room=self._room_name, error=str(exc))
            if not self._ready_event.is_set():
                self._startup_error.append(str(exc))
                self._ready_event.set()
        finally:
            await self._cleanup()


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

        session = LiveKitRoomSession(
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
            rtc_loader=_try_import_livekit_rtc,
        )
        task = asyncio.create_task(session.run(), name=f"livekit-voice-{room_name}")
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


_session_manager = LiveKitVoiceSessionManager()


def get_livekit_session_manager() -> LiveKitVoiceSessionManager:
    return _session_manager
