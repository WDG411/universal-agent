"""LiveKit WebRTC 实时语音房间会话管理与服务端 Agent 参与者适配器。

与 `/api/voice/ws` 共用同一套 `VoiceTurnPipeline`（ASR → LLM → TTS / 端侧 client_tts），
通过 LiveKit SFU 提供 UDP/Opus 媒体通道与可靠 DataChannel 控制信令，天然支持后续视频/屏幕共享扩展。
"""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from contextlib import suppress
import json
import time
from typing import Any
from uuid import UUID, uuid4

import jwt

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.speech import (
    MAX_ASR_WAV_BYTES,
    PCM_STREAM_SAMPLE_RATE,
    pcm16_to_wav,
)
from app.modules.runs.service import ChatService

from .pipeline import FastSentenceSplitter, VoiceTurnInput, VoiceTurnPipeline
from .service import VoiceService

logger = get_logger(__name__)

# LiveKit 24kHz 单声道 20ms 音频帧：480 samples * 2 bytes = 960 bytes
_LIVEKIT_OUT_SAMPLE_RATE = PCM_STREAM_SAMPLE_RATE
_LIVEKIT_OUT_CHANNELS = 1
_LIVEKIT_FRAME_SAMPLES = _LIVEKIT_OUT_SAMPLE_RATE // 50  # 20ms
_LIVEKIT_FRAME_BYTES = _LIVEKIT_FRAME_SAMPLES * 2
_ROOM_IDLE_TIMEOUT_SECONDS = 600.0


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


class _LiveKitVoiceTransportAdapter:
    """将 VoiceTurnPipeline 回调映射为 LiveKit AudioSource 音频流与可靠 DataChannel JSON 事件。"""

    def __init__(
        self,
        *,
        turn_id: int,
        send_json: Callable[[dict[str, Any]], Awaitable[None]],
        capture_pcm24k: Callable[[bytes], Awaitable[None]],
        clear_audio: Callable[[], None],
    ) -> None:
        self._turn_id = turn_id
        self._send_json = send_json
        self._capture_pcm24k = capture_pcm24k
        self._clear_audio = clear_audio
        self._pcm_remainder = bytearray()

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
        del seq, media_type
        if not audio:
            return
        self._pcm_remainder.extend(audio)
        while len(self._pcm_remainder) >= _LIVEKIT_FRAME_BYTES:
            chunk = bytes(self._pcm_remainder[:_LIVEKIT_FRAME_BYTES])
            del self._pcm_remainder[:_LIVEKIT_FRAME_BYTES]
            await self._capture_pcm24k(chunk)

    async def flush_audio(self) -> None:
        if self._pcm_remainder:
            pad_len = _LIVEKIT_FRAME_BYTES - len(self._pcm_remainder)
            self._pcm_remainder.extend(b"\x00" * pad_len)
            chunk = bytes(self._pcm_remainder)
            self._pcm_remainder.clear()
            await self._capture_pcm24k(chunk)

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
    try:
        voice_uuid = UUID(str(raw_voice_id)) if raw_voice_id else None
        kb_ids = [UUID(str(x)) for x in (session_cfg.get("kb_ids") or [])]
    except ValueError:
        return None, ("INVALID_PARAM", "音色或知识库 ID 格式无效")

    raw_system_model = session_cfg.get("system_model_id")
    turn_input = VoiceTurnInput(
        user_id=user_id,
        thread_id=thread_uuid,
        asr_model_id=str(session_cfg.get("asr_model_id") or "local:sensevoice-small"),
        voice_id=voice_uuid,
        system_model_id=str(raw_system_model) if raw_system_model else None,
        speed=max(0.8, min(1.4, float(session_cfg.get("speed") or 1.0))),
        kb_ids=kb_ids,
        models=dict(session_cfg.get("models") or {}),
        audio_bytes=wav_bytes,
        text=text_override,
        stream_pcm=True,
        skip_tts=bool(session_cfg.get("client_tts")),
        max_tts_concurrency=4,
    )
    return turn_input, None


class LiveKitVoiceSessionManager:
    """管理当前进程内活跃的 LiveKit 语音房间 Agent 参与者任务。"""

    def __init__(self) -> None:
        self._tasks: dict[str, asyncio.Task[None]] = {}

    def get_status(self) -> dict[str, Any]:
        voice_cfg = settings.voice
        if not voice_cfg.livekit_enabled:
            return {"enabled": False, "url": None, "reason": "LIVEKIT_DISABLED"}
        if not voice_cfg.livekit_api_key or not voice_cfg.livekit_api_secret or not voice_cfg.livekit_public_url:
            return {"enabled": False, "url": None, "reason": "LIVEKIT_NOT_CONFIGURED"}
        if _try_import_livekit_rtc() is None:
            return {"enabled": False, "url": None, "reason": "LIVEKIT_SDK_MISSING"}
        return {
            "enabled": True,
            "url": voice_cfg.livekit_public_url,
            "reason": None,
        }

    async def create_session(
        self,
        *,
        user_id: int,
        initial_cfg: dict[str, Any],
        voice_service: VoiceService,
        chat_service: ChatService,
    ) -> dict[str, Any]:
        status = self.get_status()
        if not status["enabled"]:
            raise ApplicationError(
                f"LiveKit WebRTC 当前未就绪（{status['reason']}），请自动回退至 WebSocket 通道",
                status_code=503,
                code=str(status["reason"] or "LIVEKIT_UNAVAILABLE"),
            )

        voice_cfg = settings.voice
        room_name = f"voice-{user_id}-{uuid4().hex[:12]}"
        user_identity = f"user-{user_id}"
        agent_identity = f"agent-{uuid4().hex[:8]}"

        user_token = build_livekit_token(
            api_key=voice_cfg.livekit_api_key,
            api_secret=voice_cfg.livekit_api_secret,
            identity=user_identity,
            room_name=room_name,
            name=f"user-{user_id}",
        )
        agent_token = build_livekit_token(
            api_key=voice_cfg.livekit_api_key,
            api_secret=voice_cfg.livekit_api_secret,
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
            ),
            name=f"livekit-voice-{room_name}",
        )
        self._tasks[room_name] = task
        task.add_done_callback(lambda _t, rn=room_name: self._tasks.pop(rn, None))

        try:
            await asyncio.wait_for(ready_event.wait(), timeout=6.0)
        except TimeoutError as exc:
            task.cancel()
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

        pcm_buffer = bytearray()
        active_turn_task: asyncio.Task[None] | None = None
        turn_counter = 0
        stop_event = asyncio.Event()
        audio_stream_tasks: set[asyncio.Task[None]] = set()
        last_activity = [time.monotonic()]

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
            if active_turn_task is not None and not active_turn_task.done():
                active_turn_task.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await active_turn_task
            active_turn_task = None
            clear_audio()

        async def run_turn(wav_bytes: bytes | None, text_override: str | None) -> None:
            nonlocal turn_counter
            turn_counter += 1
            current_turn_id = turn_counter
            last_activity[0] = time.monotonic()

            turn_input, err = _build_webrtc_turn_input(
                user_id=user_id,
                session_cfg=session_cfg,
                wav_bytes=wav_bytes,
                text_override=text_override,
            )
            if err is not None or turn_input is None:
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
            )
            try:
                await pipeline.execute(turn_input, adapter)
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001
                logger.exception(
                    "LiveKit 语音轮次执行失败",
                    room=room_name,
                    turn_id=current_turn_id,
                )
                await send_json({
                    "type": "error",
                    "code": "VOICE_WEBRTC_ERROR",
                    "message": f"语音处理异常：{exc}",
                })
                await send_json({"type": "done", "turn_id": current_turn_id, "status": "error"})

        async def consume_remote_audio(track: Any) -> None:
            stream = rtc.AudioStream(track, sample_rate=16_000, num_channels=1)
            try:
                async for frame_event in stream:
                    frame = frame_event.frame
                    raw = bytes(frame.data)
                    if not raw:
                        continue
                    last_activity[0] = time.monotonic()
                    pcm_buffer.extend(raw)
                    # 保留最近 30 秒 PCM（16kHz*2B*30s = 960KB），避免长时间静默撑大缓冲或拖慢 ASR
                    max_rolling = min(MAX_ASR_WAV_BYTES, 16_000 * 2 * 30)
                    if len(pcm_buffer) > max_rolling:
                        del pcm_buffer[: len(pcm_buffer) - max_rolling]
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

        @room.on("data_received")
        def _on_data_received(packet: Any) -> None:
            nonlocal active_turn_task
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
            cmd = data.get("type")

            async def _handle_cmd() -> None:
                nonlocal active_turn_task
                try:
                    await _dispatch_cmd()
                except asyncio.CancelledError:
                    raise
                except Exception:  # noqa: BLE001
                    logger.exception(
                        "LiveKit DataChannel 命令处理异常",
                        room=room_name,
                        cmd=cmd,
                    )

            async def _dispatch_cmd() -> None:
                nonlocal active_turn_task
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
                    # 保留最近 0.4s 预缓冲（12.8KB）避免切掉首音节，清空更早静默段
                    pre_roll = 16_000 * 2 * 4 // 10
                    if len(pcm_buffer) > pre_roll:
                        del pcm_buffer[: len(pcm_buffer) - pre_roll]
                elif cmd == "interrupt":
                    pcm_buffer.clear()
                    await cancel_active_turn()
                    await send_json({"type": "audio_abort", "turn_id": turn_counter})
                elif cmd == "speech_end":
                    if not pcm_buffer:
                        return
                    wav_bytes = pcm16_to_wav(bytes(pcm_buffer), sample_rate=16_000)
                    pcm_buffer.clear()
                    await cancel_active_turn()
                    active_turn_task = asyncio.create_task(run_turn(wav_bytes, None))
                elif cmd == "text_turn":
                    text = str(data.get("text") or "").strip()
                    if not text:
                        return
                    pcm_buffer.clear()
                    await cancel_active_turn()
                    active_turn_task = asyncio.create_task(run_turn(None, text))

            asyncio.create_task(_handle_cmd())

        try:
            await room.connect(settings.voice.livekit_url, agent_token)
            await room.local_participant.publish_track(local_track)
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
            await cancel_active_turn()
            for t in list(audio_stream_tasks):
                t.cancel()
            for t in list(audio_stream_tasks):
                with suppress(asyncio.CancelledError, Exception):
                    await t
            with suppress(Exception):
                await room.disconnect()
            logger.info("LiveKit 语音房间 Agent 已断开清理", room=room_name)


_session_manager = LiveKitVoiceSessionManager()


def get_livekit_session_manager() -> LiveKitVoiceSessionManager:
    return _session_manager
