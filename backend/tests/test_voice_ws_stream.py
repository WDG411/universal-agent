"""端到端测试全双工语音 WebSocket 主链路（防止 run_turn 缩进回归、音色互斥冲突并验证流式 PCM 直推）。"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager
import io
import json
from types import SimpleNamespace
from typing import Any
from uuid import uuid4

import av
import numpy as np
import pytest

from app.modules.auth.sessions import AccessIdentity
from app.modules.voice import ws_stream
from app.modules.voice.schemas import PlaybackRequest


class _FakeWebSocket:
    """模拟 FastAPI WebSocket，按队列投递客户端消息并记录服务端文本/二进制下行帧。"""

    def __init__(self, incoming: list[dict[str, Any]]) -> None:
        self.headers = {"authorization": "Bearer dummy"}
        self.query_params: dict[str, str] = {}
        self.app = SimpleNamespace(state=SimpleNamespace(session_revocations=None))
        self.accepted = False
        self.closed_code: int | None = None
        self.sent_json: list[dict[str, Any]] = []
        self.sent_bytes: list[bytes] = []
        self._incoming: asyncio.Queue[dict[str, Any]] = asyncio.Queue()
        for item in incoming:
            self._incoming.put_nowait(item)
        self._done_event = asyncio.Event()

    async def accept(self) -> None:
        self.accepted = True

    async def close(self, code: int = 1000, reason: str = "") -> None:
        self.closed_code = code

    async def receive(self) -> dict[str, Any]:
        return await self._incoming.get()

    async def send_text(self, text: str) -> None:
        payload = json.loads(text)
        self.sent_json.append(payload)
        if payload.get("type") == "done":
            self._done_event.set()
            self._incoming.put_nowait({"type": "websocket.disconnect"})

    async def send_bytes(self, data: bytes) -> None:
        self.sent_bytes.append(data)


class _FakeVoiceService:
    def __init__(self) -> None:
        self.preview_payloads: list[PlaybackRequest] = []
        self.transcribe_calls: list[tuple[int, str, int]] = []

    async def transcribe(self, user_id: int, asr_model_id: str, wav_bytes: bytes):
        self.transcribe_calls.append((user_id, asr_model_id, len(wav_bytes)))
        return SimpleNamespace(text="你好，请问今天天气怎么样")

    async def preview(self, user_id: int, payload: PlaybackRequest):
        self.preview_payloads.append(payload)

        async def _audio_gen() -> AsyncGenerator[bytes, None]:
            yield b"FAKE_MP3_BYTES"

        return _audio_gen(), "audio/mpeg"


class _FakeChatService:
    def __init__(self) -> None:
        self.requests: list[Any] = []

    @asynccontextmanager
    async def prepare_run(self, user_id: int, req: Any):
        self.requests.append((user_id, req))
        yield "exec", "thread", req

    async def stream_run(self, execution: Any, thread: Any, prepared: Any):
        yield SimpleNamespace(event="token", data={"content": "你好，这是完整的语音回复测试。"})
        yield SimpleNamespace(event="done", data={"status": "completed"})


def _make_real_mp3_bytes(duration_sec: float = 0.6, rate: int = 24_000) -> bytes:
    buf = io.BytesIO()
    out = av.open(buf, mode="w", format="mp3")
    stream = out.add_stream("libmp3lame", rate=rate)
    samples = (np.sin(2 * np.pi * 440 * np.arange(int(rate * duration_sec)) / rate) * 12000).astype(np.int16)
    frame = av.AudioFrame.from_ndarray(samples.reshape(1, -1), format="s16", layout="mono")
    frame.sample_rate = rate
    for pkt in stream.encode(frame):
        out.mux(pkt)
    for pkt in stream.encode(None):
        out.mux(pkt)
    out.close()
    return buf.getvalue()


@pytest.fixture(autouse=True)
def _bypass_ws_rate_limit(monkeypatch: pytest.MonkeyPatch) -> None:
    async def _noop_rate_limit(*_args: Any, **_kwargs: Any) -> None:
        return None

    monkeypatch.setattr(ws_stream, "enforce_rate_limit", _noop_rate_limit)


@pytest.mark.asyncio
async def test_ws_voice_text_turn_emits_transcript_tokens_audio_and_done(monkeypatch: pytest.MonkeyPatch) -> None:
    identity = AccessIdentity(user_id=42, sid=uuid4())

    async def _fake_auth(_ws: Any) -> AccessIdentity:
        return identity

    monkeypatch.setattr(ws_stream, "_authenticate_ws", _fake_auth)

    thread_id = str(uuid4())
    ws = _FakeWebSocket([
        {"type": "websocket.receive", "text": json.dumps({"type": "session_start", "thread_id": thread_id})},
        {"type": "websocket.receive", "text": json.dumps({"type": "text_turn", "text": "测试语音链路"})},
    ])
    voice_service = _FakeVoiceService()
    chat_service = _FakeChatService()

    await asyncio.wait_for(ws_stream.handle_voice_websocket(ws, voice_service, chat_service), timeout=3.0)

    msg_types = [m["type"] for m in ws.sent_json]
    assert "turn_start" in msg_types
    assert "transcript" in msg_types
    assert msg_types.index("turn_start") < msg_types.index("transcript")
    assert "token" in msg_types
    assert "audio_meta" in msg_types
    assert any(m["type"] == "done" and m.get("status") == "completed" for m in ws.sent_json)
    assert ws.sent_bytes == [b"FAKE_MP3_BYTES"]
    assert len(chat_service.requests) == 1
    assert chat_service.requests[0][1].voice_mode is True


@pytest.mark.asyncio
async def test_ws_voice_custom_voice_id_auto_clears_default_system_model_id(monkeypatch: pytest.MonkeyPatch) -> None:
    identity = AccessIdentity(user_id=42, sid=uuid4())

    async def _fake_auth(_ws: Any) -> AccessIdentity:
        return identity

    monkeypatch.setattr(ws_stream, "_authenticate_ws", _fake_auth)

    thread_id = str(uuid4())
    custom_voice_id = uuid4()
    ws = _FakeWebSocket([
        {
            "type": "websocket.receive",
            "text": json.dumps({
                "type": "session_start",
                "thread_id": thread_id,
                "voice_id": str(custom_voice_id),
            }),
        },
        {"type": "websocket.receive", "bytes": b"\x00\x01" * 1600},
        {"type": "websocket.receive", "text": json.dumps({"type": "speech_end"})},
    ])
    voice_service = _FakeVoiceService()
    chat_service = _FakeChatService()

    await asyncio.wait_for(ws_stream.handle_voice_websocket(ws, voice_service, chat_service), timeout=3.0)

    assert not any(m.get("code") == "TTS_FAILED" for m in ws.sent_json)
    assert any(m["type"] == "done" and m.get("status") == "completed" for m in ws.sent_json)
    assert len(voice_service.preview_payloads) >= 1
    assert voice_service.preview_payloads[0].voice_id == custom_voice_id
    assert voice_service.preview_payloads[0].system_model_id is None
    assert len(voice_service.transcribe_calls) == 1


@pytest.mark.asyncio
async def test_ws_voice_stream_pcm_emits_incremental_24k_pcm_frames(monkeypatch: pytest.MonkeyPatch) -> None:
    identity = AccessIdentity(user_id=42, sid=uuid4())

    async def _fake_auth(_ws: Any) -> AccessIdentity:
        return identity

    monkeypatch.setattr(ws_stream, "_authenticate_ws", _fake_auth)

    real_mp3 = _make_real_mp3_bytes(duration_sec=0.6)

    class _StreamingMp3VoiceService(_FakeVoiceService):
        async def preview(self, user_id: int, payload: PlaybackRequest):
            self.preview_payloads.append(payload)

            async def _gen() -> AsyncGenerator[bytes, None]:
                for i in range(0, len(real_mp3), 1024):
                    yield real_mp3[i:i + 1024]
                    await asyncio.sleep(0)

            return _gen(), "audio/mpeg"

    thread_id = str(uuid4())
    ws = _FakeWebSocket([
        {
            "type": "websocket.receive",
            "text": json.dumps({
                "type": "session_start",
                "thread_id": thread_id,
                "stream_pcm": True,
            }),
        },
        {"type": "websocket.receive", "text": json.dumps({"type": "text_turn", "text": "测试流式 PCM"})},
    ])
    voice_service = _StreamingMp3VoiceService()
    chat_service = _FakeChatService()

    await asyncio.wait_for(ws_stream.handle_voice_websocket(ws, voice_service, chat_service), timeout=5.0)

    audio_metas = [m for m in ws.sent_json if m.get("type") == "audio_meta"]
    assert len(audio_metas) >= 2
    assert all(m.get("media_type") == ws_stream.PCM_STREAM_MEDIA_TYPE for m in audio_metas)
    assert sum(len(b) for b in ws.sent_bytes) > 20_000
    assert any(m["type"] == "done" and m.get("status") == "completed" for m in ws.sent_json)


@pytest.mark.asyncio
async def test_ws_voice_client_tts_skips_server_synthesis(monkeypatch: pytest.MonkeyPatch) -> None:
    identity = AccessIdentity(user_id=42, sid=uuid4())

    async def _fake_auth(_ws: Any) -> AccessIdentity:
        return identity

    monkeypatch.setattr(ws_stream, "_authenticate_ws", _fake_auth)

    thread_id = str(uuid4())
    ws = _FakeWebSocket([
        {
            "type": "websocket.receive",
            "text": json.dumps({
                "type": "session_start",
                "thread_id": thread_id,
                "client_tts": True,
            }),
        },
        {"type": "websocket.receive", "text": json.dumps({"type": "text_turn", "text": "端侧合成测试"})},
    ])
    voice_service = _FakeVoiceService()
    chat_service = _FakeChatService()

    await asyncio.wait_for(ws_stream.handle_voice_websocket(ws, voice_service, chat_service), timeout=5.0)

    assert voice_service.preview_payloads == []
    assert ws.sent_bytes == []
    assert any(m["type"] == "token" for m in ws.sent_json)
    assert any(m["type"] == "done" and m.get("status") == "completed" for m in ws.sent_json)


def test_pack_sensevoice_assets_creates_valid_zip(tmp_path: Any) -> None:
    import zipfile
    from app.modules.voice.router import _collect_sensevoice_assets, _pack_sensevoice_zip

    (tmp_path / "model.int8.onnx").write_bytes(b"fake-onnx-data")
    (tmp_path / "tokens.txt").write_text("a 0\nb 1\n", encoding="utf-8")

    assets = _collect_sensevoice_assets(tmp_path)
    assert [a.name for a in assets] == ["model.int8.onnx", "tokens.txt"]

    archive = _pack_sensevoice_zip(assets)
    try:
        assert archive.is_file()
        with zipfile.ZipFile(archive, "r") as zf:
            assert set(zf.namelist()) == {"model.int8.onnx", "tokens.txt"}
    finally:
        archive.unlink(missing_ok=True)


@pytest.mark.asyncio
async def test_ws_voice_releases_connection_counter_on_accept_or_ready_failure(monkeypatch: pytest.MonkeyPatch) -> None:
    user_id = 98765
    ws_stream._ACTIVE_WS_BY_USER.pop(user_id, None)
    identity = AccessIdentity(user_id=user_id, sid=uuid4())

    async def _fake_auth(_ws: Any) -> AccessIdentity:
        return identity

    monkeypatch.setattr(ws_stream, "_authenticate_ws", _fake_auth)

    class _FailAcceptWS(_FakeWebSocket):
        async def accept(self) -> None:
            raise RuntimeError("handshake failed")

    with pytest.raises(RuntimeError, match="handshake failed"):
        await ws_stream.handle_voice_websocket(_FailAcceptWS([]), _FakeVoiceService(), _FakeChatService())
    assert user_id not in ws_stream._ACTIVE_WS_BY_USER

    class _FailReadyWS(_FakeWebSocket):
        async def send_text(self, text: str) -> None:
            raise ws_stream.WebSocketDisconnect(code=1006)

    await ws_stream.handle_voice_websocket(_FailReadyWS([]), _FakeVoiceService(), _FakeChatService())
    assert user_id not in ws_stream._ACTIVE_WS_BY_USER


@pytest.mark.asyncio
async def test_ws_voice_rejects_malformed_session_start_params_gracefully(monkeypatch: pytest.MonkeyPatch) -> None:
    identity = AccessIdentity(user_id=43, sid=uuid4())

    async def _fake_auth(_ws: Any) -> AccessIdentity:
        return identity

    monkeypatch.setattr(ws_stream, "_authenticate_ws", _fake_auth)

    thread_id = str(uuid4())
    ws = _FakeWebSocket([
        {
            "type": "websocket.receive",
            "text": json.dumps({
                "type": "session_start",
                "thread_id": thread_id,
                "speed": "not-a-number",
                "models": ["bad"],
            }),
        },
        {"type": "websocket.receive", "text": json.dumps({"type": "text_turn", "text": "测试异常参数"})},
    ])
    await asyncio.wait_for(ws_stream.handle_voice_websocket(ws, _FakeVoiceService(), _FakeChatService()), timeout=3.0)
    assert any(m.get("type") == "error" and m.get("code") == "INVALID_SESSION_CONFIG" for m in ws.sent_json)
    assert any(m.get("type") == "done" and m.get("status") == "error" for m in ws.sent_json)


def test_webrtc_build_turn_input_rejects_malformed_speed_models_and_kb_ids() -> None:
    from app.modules.voice.webrtc_session import _build_webrtc_turn_input

    tid = str(uuid4())
    for bad_cfg in (
        {"thread_id": tid, "speed": "fast"},
        {"thread_id": tid, "speed": float("nan")},
        {"thread_id": tid, "models": ["not-a-dict"]},
        {"thread_id": tid, "models": {"chat": 123}},
        {"thread_id": tid, "kb_ids": "not-a-list"},
    ):
        turn_input, err = _build_webrtc_turn_input(
            user_id=1, session_cfg=bad_cfg, wav_bytes=None, text_override="hi",
        )
        assert turn_input is None
        assert err is not None and err[0] == "INVALID_SESSION_CONFIG"
