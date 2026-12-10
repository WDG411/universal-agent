"""端到端测试全双工语音 WebSocket 主链路（防止 run_turn 缩进回归与音色互斥字段冲突）。"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager
import json
from types import SimpleNamespace
from typing import Any
from uuid import UUID, uuid4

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
    assert "transcript" in msg_types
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
    # 模拟客户端只传 voice_id 而未显式传 system_model_id=None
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

    # 未出现任何 TTS_FAILED 错误，且 PlaybackRequest 的互斥校验通过
    assert not any(m.get("code") == "TTS_FAILED" for m in ws.sent_json)
    assert any(m["type"] == "done" and m.get("status") == "completed" for m in ws.sent_json)
    assert len(voice_service.preview_payloads) >= 1
    assert voice_service.preview_payloads[0].voice_id == custom_voice_id
    assert voice_service.preview_payloads[0].system_model_id is None
    assert len(voice_service.transcribe_calls) == 1
