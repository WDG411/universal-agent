from __future__ import annotations

import asyncio

from app.agent.loop import run_text_turn
from app.core.config import EngineConfig
from app.voice.tts_contract import split_streaming_deltas


def test_engine_config_invariants() -> None:
    cfg = EngineConfig.from_env()
    assert cfg.voice_rag_enabled is False
    assert cfg.tts_allow_silent_fallback is False
    assert cfg.tts_sample_rate == 24000


def test_lightweight_agent_loop_streams_and_persists() -> None:
    persisted: list[str] = []

    async def _fake_llm(_prompt: str):
        for piece in ["你好", "，我是", "v2"]:
            yield piece

    async def _persist(text: str) -> None:
        persisted.append(text)

    async def _run() -> list[tuple[str, str]]:
        events: list[tuple[str, str]] = []
        async for delta in run_text_turn("hi", stream_llm=_fake_llm, on_complete=_persist):
            events.append((delta.kind, delta.content))
        return events

    result = asyncio.run(_run())
    assert result[-1] == ("done", "你好，我是v2")
    assert persisted == ["你好，我是v2"]


def test_tts_micro_chunking_flushes_first_packet_without_punctuation() -> None:
    chunks = split_streaming_deltas(["今天", "天气", "真不错", "我们", "去散步吧。"])
    assert len(chunks) >= 2
    assert 4 <= len(chunks[0]) <= 6
    assert "".join(chunks) == "今天天气真不错我们去散步吧。"
