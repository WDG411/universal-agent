# 验证自动标题的职责绑定、降级文案与异步写回。标题并发发布且手动重命名具备优先权。

import asyncio
from contextlib import aclosing
import sys
from types import SimpleNamespace
import uuid
from unittest.mock import AsyncMock, MagicMock, patch

from fastapi.testclient import TestClient
from langchain_core.messages import AIMessage
from langgraph.checkpoint.memory import MemorySaver
from langgraph.graph import START, StateGraph
import pytest

from app.modules.runs.engine.registry import AgentRegistry, AgentSpec
from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.schemas import ThreadTitleResult
from app.modules.runs.engine.state import AgentState
from app.modules.runs.engine.title import generate_thread_title
from app.main import app
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.concurrency import RunGate
from app.modules.runs.service import ChatService


if sys.platform == "win32":
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())


# 校验默认标题代理及输出清理，避免标点或超长内容进入侧栏。
@pytest.mark.asyncio
async def test_generate_thread_title_uses_router_model_and_cleans_punctuation():
    structured_mock = MagicMock()
    structured_mock.ainvoke = AsyncMock(
        return_value=ThreadTitleResult(intent="规划周末旅游", title="《周末杭州旅行规划》。")
    )
    router_mock = MagicMock()
    router_mock.with_structured_output.return_value = structured_mock

    with patch("app.modules.runs.engine.title.get_role_model", return_value=router_mock) as mock_get:
        title = await generate_thread_title("帮我规划一个杭州周末两日游方案")

    mock_get.assert_called_once_with("router", disable_streaming=True)
    assert title == "周末杭州旅行规划"


# 模型网络错误时使用首轮问题作为可读回退。
@pytest.mark.asyncio
async def test_generate_thread_title_falls_back_when_llm_errors():
    with patch("app.modules.runs.engine.title.get_role_model", side_effect=RuntimeError("network error")):
        title = await generate_thread_title("请帮我分析一下最近的接口耗时异常原因")
    assert title == "请帮我分析一下最近的接口耗时异常"


# 人为阻塞模型正文，检查标题能先通过事件流更新。
@pytest.mark.asyncio
async def test_title_is_streamed_while_graph_waits():
    release_reply = asyncio.Event()

    async def reply_node(state: AgentState):
        await release_reply.wait()
        return {"messages": [AIMessage(content="已完成")]}

    builder = StateGraph(AgentState)
    builder.add_node("reply", reply_node)
    builder.add_edge(START, "reply")
    graph = builder.compile(checkpointer=MemorySaver())
    thread = SimpleNamespace(id=uuid.uuid4(), user_id=1, title_source="default")
    threads = AsyncMock()
    threads.apply_auto_title.return_value = True
    chat = ChatService(threads, AgentRegistry(), RunGate())
    request = ChatStreamRequest(thread_id=thread.id, message="帮我规划旅行", agent_id="default")

    with patch("app.modules.runs.service.generate_thread_title", new=AsyncMock(return_value="旅行规划")):
        async with aclosing(chat.stream_run(RunExecution(graph, "default"), thread, request)) as stream:
            assert (await anext(stream)).event == "run_start"
            async with asyncio.timeout(2):
                while (event := await anext(stream)).event != "thread_title":
                    assert event.event not in {"token", "answer", "done"}
            assert event.data["title"] == "旅行规划"
            release_reply.set()
            remaining = [event.event async for event in stream]
            assert "answer" in remaining and remaining[-1] == "done"


# 对默认标题执行自动命名，后续手动设定的标题保持优先。
def test_chat_stream_auto_generates_title_for_default_new_thread():
    """验证默认“新会话”首次发消息时会自动通过意图识别节点重命名并落库"""
    def reply_node(state: AgentState):
        return {"messages": [AIMessage(content="好的，已收到。")]}

    builder = StateGraph(AgentState)
    builder.add_node("reply", reply_node)
    builder.add_edge(START, "reply")
    echo_graph = builder.compile(checkpointer=MemorySaver())

    with TestClient(app) as client:
        client.app.state.agent_registry.register(
            AgentSpec(
                agent_id="title_test_echo",
                name="Echo",
                description="test",
                graph=echo_graph,
                capabilities=["streaming"],
            )
        )

        username = f"titler_{uuid.uuid4().hex[:8]}"
        client.post("/api/auth/register", json={"username": username, "password": "password123"})
        token = client.post(
            "/api/auth/login", json={"username": username, "password": "password123"}
        ).json()["access_token"]
        headers = {"Authorization": f"Bearer {token}"}

        # 不传 title，使用默认“新会话”
        created = client.post("/api/chat-thread/create", json={}, headers=headers)
        assert created.status_code == 200
        thread_id = created.json()["thread_id"]
        assert created.json()["title"] == "新会话"

        with patch(
            "app.modules.runs.service.generate_thread_title",
            new=AsyncMock(return_value="周末旅行规划"),
        ):
            res = client.post(
                "/api/chat/stream",
                json={"thread_id": thread_id, "message": "帮我规划周末旅行", "agent_id": "title_test_echo"},
                headers=headers,
            )
            assert res.status_code == 200

        threads = client.get("/api/chat-thread/list", headers=headers).json()
        current = next(t for t in threads if t["thread_id"] == thread_id)
        assert current["title"] == "周末旅行规划"

        # 用户故意手动重命名为“新会话”后，再次发消息绝不能被自动起标题覆盖
        client.post(
            "/api/chat-thread/rename",
            json={"thread_id": thread_id, "title": "新会话"},
            headers=headers,
        )
        with patch(
            "app.modules.runs.service.generate_thread_title",
            new=AsyncMock(return_value="不应覆盖的标题"),
        ) as mock_gen:
            res2 = client.post(
                "/api/chat/stream",
                json={"thread_id": thread_id, "message": "再来一条消息", "agent_id": "title_test_echo"},
                headers=headers,
            )
            assert res2.status_code == 200
            mock_gen.assert_not_called()

        threads_after = client.get("/api/chat-thread/list", headers=headers).json()
        current_after = next(t for t in threads_after if t["thread_id"] == thread_id)
        assert current_after["title"] == "新会话"

        client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers)
