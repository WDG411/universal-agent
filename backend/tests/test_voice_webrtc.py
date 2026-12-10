"""LiveKit WebRTC 令牌签发、音频帧切分适配器、管道构建与状态检查单元测试。"""

from __future__ import annotations

from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from types import SimpleNamespace
from typing import Any
from uuid import uuid4

import jwt
import pytest

import numpy as np

from app.modules.voice.webrtc_session import (
    _LIVEKIT_FRAME_BYTES,
    LiveKitVoiceSessionManager,
    _build_webrtc_pipeline,
    _build_webrtc_turn_input,
    _LiveKitVoiceTransportAdapter,
    _ServerVadSegmenter,
    build_livekit_token,
)


def test_build_livekit_token_claims() -> None:
    secret = "test-livekit-secret-key-at-least-32-chars"
    token = build_livekit_token(
        api_key="agent_livekit_test",
        api_secret=secret,
        identity="user-42",
        room_name="voice-42-abc123",
        name="Alice",
        ttl_seconds=600,
    )
    decoded = jwt.decode(token, secret, algorithms=["HS256"])
    assert decoded["iss"] == "agent_livekit_test"
    assert decoded["sub"] == "user-42"
    assert decoded["name"] == "Alice"
    assert decoded["video"]["roomJoin"] is True
    assert decoded["video"]["room"] == "voice-42-abc123"
    assert decoded["video"]["canPublish"] is True
    assert decoded["video"]["canSubscribe"] is True
    assert decoded["video"]["canPublishData"] is True


@pytest.mark.asyncio
async def test_livekit_adapter_frames_20ms_pcm_and_events() -> None:
    events: list[dict[str, object]] = []
    frames: list[bytes] = []
    cleared = [0]

    async def send_json(payload: dict[str, object]) -> None:
        events.append(payload)

    async def capture_pcm(chunk: bytes) -> None:
        frames.append(chunk)

    adapter = _LiveKitVoiceTransportAdapter(
        turn_id=3,
        send_json=send_json,
        capture_pcm24k=capture_pcm,
        clear_audio=lambda: cleared.__setitem__(0, cleared[0] + 1),
    )

    await adapter.on_transcript("你好")
    await adapter.on_chat_event("token", {"content": "世界"})
    # 写入 2.5 帧 PCM，验证按 20ms（960B）对齐切分并在 on_done 补零刷新尾帧
    raw_pcm = b"\x01\x02" * (_LIVEKIT_FRAME_BYTES // 2 * 2 + 100)
    await adapter.on_audio_frame(0, "audio/pcm;rate=24000;channels=1;bits=16", raw_pcm)
    assert len(frames) == 2
    assert all(len(f) == _LIVEKIT_FRAME_BYTES for f in frames)

    await adapter.on_done("completed")
    assert len(frames) == 3
    assert len(frames[2]) == _LIVEKIT_FRAME_BYTES

    await adapter.on_audio_abort()
    assert cleared[0] == 1
    assert [e["type"] for e in events] == ["transcript", "token", "done", "audio_abort"]


def test_build_webrtc_turn_input_validation_and_types() -> None:
    tid = uuid4()
    vid = uuid4()
    kbid = uuid4()

    turn_input, err = _build_webrtc_turn_input(
        user_id=7,
        session_cfg={
            "thread_id": str(tid),
            "asr_model_id": "local:sensevoice-small",
            "voice_id": str(vid),
            "system_model_id": None,
            "speed": 1.8,
            "kb_ids": [str(kbid)],
            "models": {"chat": "deepseek"},
            "client_tts": False,
        },
        wav_bytes=b"RIFF....",
        text_override=None,
    )
    assert err is None
    assert turn_input is not None
    assert turn_input.user_id == 7
    assert turn_input.thread_id == tid
    assert turn_input.voice_id == vid
    assert turn_input.kb_ids == [kbid]
    assert turn_input.speed == 1.4
    assert turn_input.audio_bytes == b"RIFF...."
    assert turn_input.text is None
    assert turn_input.stream_pcm is True
    assert turn_input.skip_tts is False

    # 缺失或非法 UUID 应返回结构化错误而非抛出未捕获异常
    bad_input, bad_err = _build_webrtc_turn_input(
        user_id=7,
        session_cfg={"thread_id": "not-a-uuid"},
        wav_bytes=None,
        text_override="hi",
    )
    assert bad_input is None
    assert bad_err is not None and bad_err[0] == "INVALID_THREAD"


@pytest.mark.asyncio
async def test_webrtc_pipeline_execute_end_to_end() -> None:
    """回归测试：验证 WebRTC 路径正确以关键字参数构造 VoiceTurnPipeline 并调用 execute()。"""

    class _FakeVoiceService:
        async def transcribe(self, user_id: int, asr_model_id: str, wav_bytes: bytes) -> Any:
            del user_id, asr_model_id, wav_bytes
            return SimpleNamespace(text="测试一下语音通话")

        async def preview(self, user_id: int, payload: Any) -> tuple[AsyncIterator[bytes], str]:
            del user_id, payload

            async def _gen() -> AsyncIterator[bytes]:
                yield b"\x01\x00" * (_LIVEKIT_FRAME_BYTES // 2)

            return _gen(), "audio/pcm;rate=24000;channels=1;bits=16"

    class _FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, user_id: int, req: Any):
            del user_id
            yield "exec", "thread", req

        async def stream_run(self, execution: Any, thread: Any, prepared: Any):
            del execution, thread, prepared
            yield SimpleNamespace(event="token", data={"content": "收到，WebRTC 通话已恢复正常。"})
            yield SimpleNamespace(event="done", data={"status": "completed"})

    events: list[dict[str, object]] = []
    frames: list[bytes] = []

    async def send_json(payload: dict[str, object]) -> None:
        events.append(payload)

    async def capture_pcm(chunk: bytes) -> None:
        frames.append(chunk)

    pipeline = _build_webrtc_pipeline(
        voice_service=_FakeVoiceService(),  # type: ignore[arg-type]
        chat_service=_FakeChatService(),  # type: ignore[arg-type]
    )
    turn_input, err = _build_webrtc_turn_input(
        user_id=1,
        session_cfg={
            "thread_id": str(uuid4()),
            "system_model_id": "local:edge-tts:zh-CN-XiaoxiaoNeural",
            "speed": 1.0,
            "client_tts": False,
        },
        wav_bytes=b"RIFFfakewav",
        text_override=None,
    )
    assert err is None and turn_input is not None

    adapter = _LiveKitVoiceTransportAdapter(
        turn_id=1,
        send_json=send_json,
        capture_pcm24k=capture_pcm,
        clear_audio=lambda: None,
    )
    await pipeline.execute(turn_input, adapter)

    event_types = [e["type"] for e in events]
    assert "transcript" in event_types
    assert "token" in event_types
    assert event_types[-1] == "done"
    assert len(frames) >= 1
    assert all(len(f) == _LIVEKIT_FRAME_BYTES for f in frames)


def test_livekit_status_disabled_by_default() -> None:
    manager = LiveKitVoiceSessionManager()
    status = manager.get_status()
    assert status["enabled"] is False
    assert status["reason"] == "LIVEKIT_DISABLED"


def _make_pcm_frame(amplitude: float, ms: int = 20, sample_rate: int = 16_000) -> bytes:
    samples = int(sample_rate * ms / 1000)
    t = np.arange(samples, dtype=np.float32) / sample_rate
    wave = (np.sin(2.0 * np.pi * 440.0 * t) * amplitude * 32767.0).astype("<i2")
    return wave.tobytes()


def test_server_vad_cuts_at_420ms_silence_and_avoids_duplicate_flush() -> None:
    vad = _ServerVadSegmenter()
    silence = _make_pcm_frame(0.0, ms=20)
    speech = _make_pcm_frame(0.15, ms=20)

    # 先喂 100ms 静音作为预滚缓冲
    for _ in range(5):
        res = vad.feed(silence, ai_active=False)
        assert not res.speech_started
        assert res.utterance_wav is None

    # 喂入 360ms 语音（18 x 20ms）
    started = False
    for _ in range(18):
        res = vad.feed(speech, ai_active=False)
        if res.speech_started:
            started = True
        assert res.utterance_wav is None
    assert started is True
    assert vad.in_speech is True

    # 喂入 400ms 尾静音（20 帧）尚未切分，第 21 帧（420ms）应立刻切分输出 WAV
    for _ in range(20):
        res = vad.feed(silence, ai_active=False)
        assert res.utterance_wav is None
    cut = vad.feed(silence, ai_active=False)
    assert cut.speech_ended is True
    assert cut.utterance_wav is not None
    assert cut.utterance_wav[:4] == b"RIFF"
    assert vad.in_speech is False

    # 客户端滞后补发的 speech_end（force_flush）应幂等返回 None，避免重复触发轮次
    assert vad.force_flush() is None


def test_server_vad_barge_in_requires_higher_energy_when_ai_active() -> None:
    vad = _ServerVadSegmenter()
    soft = _make_pcm_frame(0.04, ms=20)  # RMS ~0.028，高于静默阈值但低于打断阈值 0.045
    loud = _make_pcm_frame(0.12, ms=20)  # RMS ~0.085，高于打断阈值

    for _ in range(15):
        res = vad.feed(soft, ai_active=True)
        assert not res.speech_started
        assert not res.barge_in

    triggered = False
    for _ in range(12):
        res = vad.feed(loud, ai_active=True)
        if res.speech_started and res.barge_in:
            triggered = True
            break
    assert triggered is True
