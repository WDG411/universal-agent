"""单连接后端直推流式语音对话编排器单测：覆盖后端断句、顺序音频推帧与合规中断清队。"""

from __future__ import annotations

import base64
from contextlib import asynccontextmanager
import json
from types import SimpleNamespace
from uuid import uuid4

import pytest

from app.modules.runs.events import RunEvent
from app.modules.voice.chat_stream import stream_voice_chat_sse
from app.modules.voice.pipeline import StandardSentenceSplitter
from app.modules.voice.schemas import Transcription


def _parse_sse(frames: list[str]) -> list[tuple[str, dict]]:
    parsed: list[tuple[str, dict]] = []
    for raw in frames:
        event = ""
        data = {}
        for line in raw.strip().splitlines():
            if line.startswith("event: "):
                event = line[7:]
            elif line.startswith("data: "):
                data = json.loads(line[6:])
        parsed.append((event, data))
    return parsed


def test_standard_sentence_splitter_splits_and_flushes_cleanly():
    buf = StandardSentenceSplitter()
    assert buf.feed("你好") == []
    assert buf.feed("，我是你的语音助手，很高兴见到你。") == ["你好，我是你的语音助手，很高兴见到你。"]
    # 代码块未闭合期间不切分
    assert buf.feed("下面看代码```python\nprint(1)\n") == []
    assert buf.feed("```说完啦。") == ["下面看代码 代码见文字回复。"]
    assert buf.feed("尾句") == []
    assert buf.flush() == ["说完啦。", "尾句"]


@pytest.mark.asyncio
async def test_stream_voice_chat_sse_emits_transcript_tokens_and_ordered_audio_chunks():
    synthesized: list[str] = []

    class FakeVoiceService:
        async def transcribe(self, _user_id, _model_id, _audio):
            return Transcription(text="今天天气怎么样")

        async def preview(self, _user_id, payload):
            synthesized.append(payload.text or "")

            async def _gen():
                yield f"AUDIO:{payload.text}".encode("utf-8")

            return _gen(), "audio/mpeg"

    class FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, _user_id, req):
            assert req.voice_mode is True
            yield object(), SimpleNamespace(id=req.thread_id), req

        async def stream_run(self, _execution, _thread, _req):
            yield RunEvent("run_start", {"run_id": "r1"})
            yield RunEvent("token", {"run_id": "r1", "message_id": "m1", "content": "今天天气非常不错，适合出门散步。"})
            yield RunEvent("token", {"run_id": "r1", "message_id": "m1", "content": "记得带件薄外套。"})
            yield RunEvent("done", {"run_id": "r1", "status": "completed"})

    frames = [
        frame
        async for frame in stream_voice_chat_sse(
            user_id=1,
            thread_id=uuid4(),
            audio_bytes=b"RIFFwav",
            asr_model_id="local:sensevoice-small",
            voice_id=None,
            system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural",
            speed=1.1,
            kb_ids=[],
            models={},
            voice_service=FakeVoiceService(),  # type: ignore[arg-type]
            chat_service=FakeChatService(),  # type: ignore[arg-type]
        )
    ]
    events = _parse_sse(frames)
    names = [name for name, _ in events]
    assert names[0] == "transcript"
    assert events[0][1]["text"] == "今天天气怎么样"
    audio_events = [data for name, data in events if name == "audio_chunk"]
    assert len(audio_events) == 2
    assert [e["seq"] for e in audio_events] == [0, 1]
    assert base64.b64decode(audio_events[0]["audio_b64"]).decode("utf-8") == "AUDIO:今天天气非常不错，适合出门散步。"
    assert base64.b64decode(audio_events[1]["audio_b64"]).decode("utf-8") == "AUDIO:记得带件薄外套。"
    assert names[-1] == "done"


@pytest.mark.asyncio
async def test_stream_voice_chat_sse_aborts_audio_on_compliance_violation():
    class FakeVoiceService:
        async def transcribe(self, _user_id, _model_id, _audio):
            return Transcription(text="测试违规")

        async def preview(self, _user_id, _payload):
            async def _gen():
                yield b"AUDIO"

            return _gen(), "audio/mpeg"

    class FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, _user_id, req):
            yield object(), SimpleNamespace(id=req.thread_id), req

        async def stream_run(self, _execution, _thread, _req):
            yield RunEvent("run_start", {"run_id": "r2"})
            yield RunEvent("token", {"run_id": "r2", "message_id": "m2", "content": "这是一句很长的草稿内容，准备合成。"})
            yield RunEvent("compliance_violation", {"run_id": "r2", "message_id": "m2", "content": "已拦截"})
            yield RunEvent("done", {"run_id": "r2", "status": "completed"})

    frames = [
        frame
        async for frame in stream_voice_chat_sse(
            user_id=1,
            thread_id=uuid4(),
            audio_bytes=b"RIFFwav",
            asr_model_id="local:sensevoice-small",
            voice_id=None,
            system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural",
            speed=1.0,
            kb_ids=[],
            models={},
            voice_service=FakeVoiceService(),  # type: ignore[arg-type]
            chat_service=FakeChatService(),  # type: ignore[arg-type]
        )
    ]
    events = _parse_sse(frames)
    names = [name for name, _ in events]
    assert "audio_abort" in names
    assert "compliance_violation" in names
    assert names[-1] == "done"
