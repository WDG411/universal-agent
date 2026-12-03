# 验证模型生成的标题先于正文发布，以及手动标题的优先级。

import asyncio
from contextlib import aclosing
from types import SimpleNamespace
from unittest.mock import AsyncMock, MagicMock, Mock
from uuid import uuid4

from fastapi.testclient import TestClient
from langchain_core.messages import AIMessage
from langgraph.checkpoint.memory import MemorySaver
from langgraph.graph import START, StateGraph
import pytest

from app.main import create_app
from app.modules.runs.concurrency import RunGate
from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.model_strategies import ModelIntentStrategy
from app.modules.runs.engine.router import IntentRouter
from app.modules.runs.engine.schemas import RouteDecision
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState, ModelSelection
from app.modules.runs.engine.strategies import IntentStrategy
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import ChatService


def build_title_test_graph(reply, strategy: IntentStrategy):
    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)
    builder.add_node("route_node", IntentRouter(strategy))
    builder.add_node("normal", reply)
    builder.add_node("chitchat", reply)
    builder.add_edge(START, "route_node")
    return builder.compile(checkpointer=MemorySaver())


@pytest.mark.asyncio
async def test_one_intent_call_streams_title_before_reply():
    release_reply = asyncio.Event()

    async def reply_node(_state: AgentState):
        await release_reply.wait()
        return {"messages": [AIMessage(content="已完成")]}

    model = MagicMock()
    classify = AsyncMock(return_value=RouteDecision(branch="normal", reason="制定计划", title="《旅行规划》。"))
    model.with_structured_output.return_value.ainvoke = classify
    resolve = Mock(return_value=model)
    execution = RunExecution(build_title_test_graph(reply_node, ModelIntentStrategy(resolve)))
    thread = SimpleNamespace(id=uuid4(), user_id=1, title_source="default")
    threads = AsyncMock()
    threads.apply_auto_title.return_value = True
    chat = ChatService(threads, execution, RunGate())
    request = ChatStreamRequest(thread_id=thread.id, message="帮我规划旅行", models={"router": "intent-model"})

    async with aclosing(chat.stream_run(execution, thread, request)) as stream:
        assert (await anext(stream)).event == "run_start"
        async with asyncio.timeout(3):
            while (event := await anext(stream)).event != "thread_title":
                assert event.event not in {"token", "answer", "done"}

        # 正文节点仍被阻塞时，侧栏标题已持久化并可由 SSE 接收。
        assert event.data["title"] == "旅行规划"
        threads.apply_auto_title.assert_awaited_once_with(thread.user_id, thread.id, "旅行规划")
        release_reply.set()
        remaining = [event.event async for event in stream]
        assert "answer" in remaining and remaining[-1] == "done"

    classify.assert_awaited_once()
    resolve.assert_called_once_with("router", ModelSelection(model_id="intent-model", is_override=True, user_id=1))


def test_router_error_uses_excerpt_and_manual_title_takes_precedence(configure_ollama_catalog):
    def reply_node(_state: AgentState):
        return {"messages": [AIMessage(content="好的，已收到。")]}

    model = MagicMock()
    classify = AsyncMock(side_effect=[
        RuntimeError("network error"),
        RouteDecision(branch="normal", reason="追问", title="不应覆盖"),
    ])
    model.with_structured_output.return_value.ainvoke = classify
    strategy = ModelIntentStrategy(Mock(return_value=model))

    with TestClient(create_app(), backend_options={"loop_factory": asyncio.SelectorEventLoop}) as client:
        client.app.state.execution = RunExecution(build_title_test_graph(reply_node, strategy))
        login = {"username": f"titler_{uuid4().hex[:8]}", "password": "password123"}
        client.post("/api/auth/register", json=login).raise_for_status()
        token = client.post("/api/auth/login", json=login).json()["access_token"]
        headers = {"Authorization": f"Bearer {token}"}
        configure_ollama_catalog(client, headers, embedding=False)

        created = client.post("/api/chat-thread/create", json={}, headers=headers).json()
        thread_id = created["thread_id"]
        assert created["title"] == "新会话"

        response = client.post(
            "/api/chat/stream",
            json={"thread_id": thread_id, "message": "  帮我规划   周末旅行。  "},
            headers=headers,
        )
        response.raise_for_status()
        assert "event: thread_title" in response.text
        threads = client.get("/api/chat-thread/list", headers=headers).json()
        assert next(item for item in threads if item["thread_id"] == thread_id)["title"] == "帮我规划 周末旅行"

        # 标题来源优先，手动设为“新会话”仍然受保护。
        client.post(
            "/api/chat-thread/rename",
            json={"thread_id": thread_id, "title": "新会话"},
            headers=headers,
        ).raise_for_status()
        response = client.post(
            "/api/chat/stream",
            json={"thread_id": thread_id, "message": "接着说"},
            headers=headers,
        )
        response.raise_for_status()
        assert "event: thread_title" not in response.text
        assert classify.await_count == 2
        prompt_messages = classify.await_args_list[1].args[0]
        assert "本轮需要标题：否" in prompt_messages[-1].content
        threads = client.get("/api/chat-thread/list", headers=headers).json()
        assert next(item for item in threads if item["thread_id"] == thread_id)["title"] == "新会话"
        client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers).raise_for_status()
