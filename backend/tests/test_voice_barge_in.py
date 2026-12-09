"""两层语义打断（Semantic Barge-in）与预转写文本直通测试。"""

from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
from types import SimpleNamespace
from uuid import uuid4

import pytest

from app.modules.runs.events import RunEvent
from app.modules.voice import barge_in
from app.modules.voice.chat_stream import stream_voice_chat_sse
from app.modules.voice.schemas import Transcription


@pytest.mark.parametrize(
    ("utterance", "expected_action"),
    [
        ("", "ignore"),
        ("嗯嗯，好的。", "ignore"),
        ("哦哦", "ignore"),
        ("哈哈哈", "ignore"),
        ("继续", "ignore"),
        ("停一下", "interrupt"),
        ("别说了，换个话题", "interrupt"),
        ("等等，不是这个", "interrupt"),
    ],
)
def test_fast_rule_gate_filters_backchannel_and_explicit_stop(utterance: str, expected_action: str):
    result = barge_in.classify_barge_in_fast(utterance)
    assert result is not None
    assert result[0] == expected_action


@pytest.mark.asyncio
async def test_evaluate_barge_in_uses_semantic_model_for_contextual_utterance(monkeypatch):
    class FakeStructured:
        def __init__(self, action: str) -> None:
            self._action = action

        async def ainvoke(self, _messages, config=None):
            return barge_in._BargeInVerdict(action=self._action)

    class FakeModel:
        def __init__(self, action: str) -> None:
            self._action = action

        def with_structured_output(self, _schema):
            return FakeStructured(self._action)

    async def fake_resolve_ignore(_uid, _models=None):
        return FakeModel("ignore")

    monkeypatch.setattr(barge_in, "_resolve_classifier_model", fake_resolve_ignore)
    res_ignore = await barge_in.evaluate_barge_in(
        user_id=1,
        text="原来是这么回事啊，感觉挺有道理的",
        speaking_context="第一点是我们可以把缓存放到本地内存里，减少网络开销。",
    )
    assert res_ignore.action == "ignore"
    assert res_ignore.reason == "semantic_backchannel"

    async def fake_resolve_interrupt(_uid, _models=None):
        return FakeModel("interrupt")

    monkeypatch.setattr(barge_in, "_resolve_classifier_model", fake_resolve_interrupt)
    res_interrupt = await barge_in.evaluate_barge_in(
        user_id=1,
        text="那如果内存不够用怎么办，会自动清理吗",
        speaking_context="第一点是我们可以把缓存放到本地内存里，减少网络开销。",
    )
    assert res_interrupt.action == "interrupt"
    assert res_interrupt.reason == "semantic_interrupt"
    assert res_interrupt.text == "那如果内存不够用怎么办，会自动清理吗"


@pytest.mark.asyncio
async def test_evaluate_barge_in_falls_back_gracefully_on_timeout(monkeypatch):
    class SlowStructured:
        async def ainvoke(self, _messages, config=None):
            await asyncio.sleep(5)
            return barge_in._BargeInVerdict(action="ignore")

    class SlowModel:
        def with_structured_output(self, _schema):
            return SlowStructured()

    async def fake_resolve(_uid, _models=None):
        return SlowModel()

    monkeypatch.setattr(barge_in, "_resolve_classifier_model", fake_resolve)
    monkeypatch.setattr(barge_in, "_SEMANTIC_TIMEOUT_SECONDS", 0.05)

    res = await barge_in.evaluate_barge_in(
        user_id=1,
        text="请问明天北京天气怎么样？",
        speaking_context="今天上海多云。",
    )
    assert res.action == "interrupt"
    assert res.reason == "fallback_question"


@pytest.mark.asyncio
async def test_stream_voice_chat_skips_duplicate_asr_when_text_provided():
    asr_called = False

    class FakeVoiceService:
        async def transcribe(self, *_args, **_kwargs):
            nonlocal asr_called
            asr_called = True
            return Transcription(text="不应调用")

        async def preview(self, _uid, _payload):
            async def gen():
                yield b"fake-audio"
            return gen(), "audio/mpeg"

    class FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, _uid, req):
            assert req.message == "帮我查一下明天的天气"
            assert req.voice_mode is True
            yield SimpleNamespace(), SimpleNamespace(), SimpleNamespace()

        async def stream_run(self, *_args):
            yield RunEvent(event="token", data={"content": "明天晴天，气温二十度。"})
            yield RunEvent(event="done", data={"status": "completed"})

    frames = [
        frame
        async for frame in stream_voice_chat_sse(
            user_id=1,
            thread_id=uuid4(),
            text="帮我查一下明天的天气",
            asr_model_id="local/sensevoice-small",
            voice_id=None,
            system_model_id="edge/zh-cn-xiaoxiao",
            speed=1.0,
            kb_ids=[],
            models={},
            voice_service=FakeVoiceService(),  # type: ignore[arg-type]
            chat_service=FakeChatService(),  # type: ignore[arg-type]
        )
    ]
    assert not asr_called
    joined = "".join(frames)
    assert "event: transcript" in joined
    assert "帮我查一下明天的天气" in joined
    assert "event: audio_chunk" in joined
    assert "event: done" in joined
