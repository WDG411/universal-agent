"""语音专用图（voice_graph）与非阻塞合规收口单测。"""

from __future__ import annotations

from unittest.mock import AsyncMock
from uuid import uuid4

from langchain_core.messages import AIMessageChunk
import pytest

from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.graphs.voice_graph import VOICE_SYSTEM_PROMPT
from app.modules.runs.engine.schemas import ReviewDecision
from app.modules.runs.engine.state import AgentRuntimeContext
from app.modules.runs.schemas import ChatStreamRequest


class _FakeGraph:
    def __init__(self, tag: str) -> None:
        self.tag = tag
        self.called = 0
        self.state_values = {"messages": [], "review_passed": True}

    async def astream(self, _graph_input, **_kwargs):
        self.called += 1
        yield ((), "tasks", {"id": "t1", "name": self.tag})
        yield ((), "messages", (AIMessageChunk(id="m1", content="你好，我在听。"), {"langgraph_node": self.tag}))
        yield ((), "tasks", {"id": "t1", "name": self.tag, "result": {}})

    async def aget_state(self, _config):
        class _Snap:
            values = self.state_values
            next = ()
            tasks = ()

        return _Snap()

    async def aupdate_state(self, _config, values, **_kwargs):
        self.state_values.update(values)


@pytest.mark.asyncio
async def test_voice_mode_dispatches_to_voice_graph_and_skips_blocking_finalize_review():
    text_graph = _FakeGraph("route_node")
    voice_graph = _FakeGraph("voice_agent")
    review_calls: list[str] = []

    async def fake_review(**kwargs):
        review_calls.append(kwargs.get("candidate_text", ""))
        return ReviewDecision(passed=True, comment="ok")

    execution = RunExecution(
        graph=text_graph,  # type: ignore[arg-type]
        voice_graph=voice_graph,  # type: ignore[arg-type]
        review_strategy=fake_review,
    )
    ctx = AgentRuntimeContext(user_id=1)

    events = [
        ev
        async for ev in execution.events(
            run_id="r-voice",
            thread_id=uuid4(),
            context=ctx,
            message="你好",
            voice_mode=True,
        )
    ]

    assert voice_graph.called == 1
    assert text_graph.called == 0
    # 语音模式下不应在流结束后发出阻塞性的 review_node 收口复审事件
    assert not any(ev.event == "node_start" and ev.data.get("node") == "review_node" for ev in events)
    assert any(ev.event == "done" and ev.data.get("status") == "completed" for ev in events)
    assert "口语" in VOICE_SYSTEM_PROMPT

    # 文字模式（voice_mode=False）走主图，同样采用非阻塞合规收口（输出完毕即结束，不等待终稿复审）
    text_events = [
        ev
        async for ev in execution.events(
            run_id="r-text",
            thread_id=uuid4(),
            context=ctx,
            message="你好",
            voice_mode=False,
        )
    ]
    assert text_graph.called == 1
    assert not any(ev.event == "node_start" and ev.data.get("node") == "review_node" for ev in text_events)
    assert any(ev.event == "done" and ev.data.get("status") == "completed" for ev in text_events)


def test_chat_stream_request_defaults_voice_mode_false():
    req = ChatStreamRequest(thread_id=uuid4(), message="你好")
    assert req.voice_mode is False
    voice_req = ChatStreamRequest(thread_id=uuid4(), message="你好", voice_mode=True)
    assert voice_req.voice_mode is True
