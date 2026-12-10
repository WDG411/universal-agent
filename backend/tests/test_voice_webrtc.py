"""LiveKit WebRTC 令牌签发、音频帧切分适配器与状态检查单元测试。"""

from __future__ import annotations

import asyncio

import jwt
import pytest

from app.modules.voice.webrtc_session import (
    _LIVEKIT_FRAME_BYTES,
    LiveKitVoiceSessionManager,
    _LiveKitVoiceTransportAdapter,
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


def test_livekit_status_disabled_by_default() -> None:
    manager = LiveKitVoiceSessionManager()
    status = manager.get_status()
    assert status["enabled"] is False
    assert status["reason"] == "LIVEKIT_DISABLED"
