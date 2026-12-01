# 覆盖真实 HTTP 生命周期、权限、会话、流式交互与执行记录。可控图替身让 HITL 顺序可重复。

import asyncio
import sys
import uuid
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

from fastapi.testclient import TestClient
from langchain_core.messages import AIMessage
from langgraph.checkpoint.memory import MemorySaver
from langgraph.graph import START, StateGraph
from langgraph.prebuilt import ToolNode
from langgraph.runtime import Runtime
from langgraph.types import interrupt
from psycopg import connect, sql
import pytest

from app.core.config import settings
from app.modules.runs.engine.registry import AgentRegistry, AgentSpec
from app.modules.runs.engine.serialization import extract_pending_interrupt
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState
from app.modules.runs.engine.tools import ask_human
from app.main import app
from app.modules.runs.exceptions import ThreadBusyError
from app.modules.runs.concurrency import RunGate
from app.modules.runs.schemas import ChatResumeRequest, ChatStreamRequest
from app.modules.runs.service import ChatService


if sys.platform == "win32":
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())


# 将工具调用构造成稳定图节点，以真实 interrupt 和恢复路径模拟暂停。
def _build_hitl_tool_test_graph():
    """直接用通用的 ask_human 工具构建测试图，验证工具内 interrupt() 与 resume 全闭环"""
    def trigger_ask_human(state: AgentState):
        return {
            "messages": [
                AIMessage(
                    content="",
                    tool_calls=[
                        {
                            "id": "tc_ask_1",
                            "name": "ask_human",
                            "args": {
                                "title": "选择旅行偏好",
                                "question": "你更喜欢哪种周末旅行节奏？",
                                "options": ["轻松休闲", "深度徒步"],
                                "multi_select": True,
                            },
                        }
                    ],
                )
            ]
        }

    builder = StateGraph(AgentState)
    builder.add_node("trigger", trigger_ask_human)
    builder.add_node("tools", ToolNode([ask_human]))
    builder.add_edge(START, "trigger")
    builder.add_edge("trigger", "tools")
    parent = StateGraph(AgentState)
    parent.add_node("task_agent", builder.compile())
    parent.add_edge(START, "task_agent")
    return parent.compile(checkpointer=MemorySaver())


# 通过 FastAPI 生命周期初始化存储和图，并注册测试用 HITL 入口。
@pytest.fixture(scope="module")
def client():
    with TestClient(app) as test_client:
        test_client.app.state.agent_registry.register(
            AgentSpec(
                agent_id="hitl_test",
                name="HITL 工具测试图",
                description="用于端到端测试通用 ask_human 工具的 interrupt / 409 / resume 闭环",
                graph=_build_hitl_tool_test_graph(),
                capabilities=["hitl"],
            )
        )
        yield test_client


# 确认应用已完成启动，健康探针返回稳定响应。
def test_health(client: TestClient):
    res = client.get("/health")
    assert res.status_code == 200
    assert res.json() == {"status": "ok"}


# 用户级入库通知订阅也必须验证访问令牌。
def test_knowledge_events_requires_authentication(client: TestClient):
    response = client.get("/api/knowledge/events")
    assert response.status_code == 401


# 串起注册登录、会话 CRUD、任务挂起、刷新历史、继续执行与尝试记录。
def test_auth_and_thread_crud_and_hitl_flow(client: TestClient):
    # 1. 未认证访问应返回 401
    unauth = client.get("/api/chat-thread/list")
    assert unauth.status_code == 401
    assert unauth.json()["code"] == "UNAUTHORIZED"

    # 2. 注册 & 重复注册 409 & 登录获取 JWT
    username = f"tester_{uuid.uuid4().hex[:8]}"
    reg = client.post("/api/auth/register", json={"username": username, "password": "password123"})
    assert reg.status_code == 200
    assert reg.json()["username"] == username

    dup_reg = client.post("/api/auth/register", json={"username": username, "password": "password123"})
    assert dup_reg.status_code == 409
    assert dup_reg.json()["code"] == "USERNAME_ALREADY_EXISTS"

    login = client.post("/api/auth/login", json={"username": username, "password": "password123"})
    assert login.status_code == 200
    token = login.json()["access_token"]
    headers = {"Authorization": f"Bearer {token}"}

    me = client.get("/api/auth/me", headers=headers)
    assert me.status_code == 200
    assert me.json()["username"] == username

    # 2.5 元数据接口：应返回通用助手与两个子工作流入口（无独立 hitl_assistant），以及已预加载模型列表
    agents_res = client.get("/api/meta/agents", headers=headers)
    assert agents_res.status_code == 200
    agent_ids = {item["agent_id"] for item in agents_res.json()}
    assert {"default", "task_agent", "knowledge_agent"}.issubset(agent_ids)
    assert "hitl_assistant" not in agent_ids

    models_res = client.get("/api/meta/models", headers=headers)
    assert models_res.status_code == 200
    assert len(models_res.json()["loaded_models"]) >= 1
    roles = {role["role"]: role for role in models_res.json()["role_options"]}
    assert set(roles) == {"router", "default_chat", "reviewer", "title", "query_expansion", "embedding", "rerank"}
    assert roles["embedding"]["kind"] == "embedding"
    assert roles["embedding"]["default_model"] in roles["embedding"]["models"]

    # 3. 会话 CRUD
    created = client.post("/api/chat-thread/create", json={"title": "Phase1 测试会话"}, headers=headers)
    assert created.status_code == 200
    thread_id = created.json()["thread_id"]

    invalid_model = client.post(
        "/api/chat/stream", headers=headers,
        json={
            "thread_id": thread_id, "agent_id": "default", "message": "你好",
            "models": {"router": roles["embedding"]["default_model"]},
        },
    )
    assert invalid_model.status_code == 422
    assert invalid_model.json()["code"] == "INVALID_ROLE_MODEL"

    listed = client.get("/api/chat-thread/list", headers=headers)
    assert listed.status_code == 200
    assert any(item["thread_id"] == thread_id for item in listed.json())

    renamed = client.post(
        "/api/chat-thread/rename",
        json={"thread_id": thread_id, "title": "重命名后的会话"},
        headers=headers,
    )
    assert renamed.status_code == 200
    assert renamed.json()["title"] == "重命名后的会话"

    msgs = client.get(
        "/api/chat-thread/messages",
        params={"thread_id": thread_id, "agent_id": "default"},
        headers=headers,
    )
    assert msgs.status_code == 200
    assert msgs.json()["pending_interrupt"] is None

    state = client.get(
        "/api/chat-thread/state",
        params={"thread_id": thread_id, "agent_id": "default"},
        headers=headers,
    )
    assert state.status_code == 200
    assert state.json()["thread_id"] == thread_id

    # 3.5 未知 agent_id 应在开流前返回 404 AGENT_NOT_FOUND
    bad_agent = client.post(
        "/api/chat/stream",
        json={"thread_id": thread_id, "message": "hello", "agent_id": "not_exist_agent"},
        headers=headers,
    )
    assert bad_agent.status_code == 404
    assert bad_agent.json()["code"] == "AGENT_NOT_FOUND"

    # 4. 通用 ask_human 工具触发中断 -> 查询历史带回 pending_interrupt -> 直接发消息 409 -> resume 恢复完成
    stream_res = client.post(
        "/api/chat/stream",
        json={"thread_id": thread_id, "message": "帮我规划周末旅行", "agent_id": "hitl_test"},
        headers=headers,
    )
    assert stream_res.status_code == 200
    assert "event: tool_call" in stream_res.text
    assert "event: node_start" in stream_res.text
    assert "event: node_end" in stream_res.text
    assert '"node": "task_agent.tools"' in stream_res.text
    assert '"task_id":' in stream_res.text
    assert "event: interrupt" in stream_res.text
    assert '"status": "interrupted"' in stream_res.text or '"status":"interrupted"' in stream_res.text

    # 模拟页面刷新：从 /messages 拉回挂起中断项并拿到动态 interrupt_id
    pending_res = client.get(
        "/api/chat-thread/messages",
        params={"thread_id": thread_id, "agent_id": "hitl_test"},
        headers=headers,
    )
    assert pending_res.status_code == 200
    pending = pending_res.json()["pending_interrupt"]
    assert pending is not None
    assert pending["kind"] == "input"
    assert pending["payload"]["options"] == ["轻松休闲", "深度徒步"]
    calls = [call for item in pending_res.json()["messages"] for call in item["tool_calls"]]
    assert [(call["name"], call["output"]) for call in calls] == [("ask_human", None)]

    conflict_res = client.post(
        "/api/chat/stream",
        json={"thread_id": thread_id, "message": "绕过中断直接发消息", "agent_id": "hitl_test"},
        headers=headers,
    )
    assert conflict_res.status_code == 409
    assert conflict_res.json()["code"] == "THREAD_INTERRUPTED"

    resume_res = client.post(
        "/api/chat/resume",
        json={
            "thread_id": thread_id,
            "interrupt_id": pending["interrupt_id"],
            "agent_id": "hitl_test",
            "decision": {"action": "input", "data": {"selected": ["轻松休闲"], "text": "预算2000内"}},
        },
        headers=headers,
    )
    assert resume_res.status_code == 200
    assert "event: tool_result" in resume_res.text
    assert "轻松休闲" in resume_res.text
    assert '"status": "completed"' in resume_res.text or '"status":"completed"' in resume_res.text
    completed_history = client.get(
        "/api/chat-thread/messages",
        params={"thread_id": thread_id, "agent_id": "hitl_test"},
        headers=headers,
    ).json()
    assert completed_history["pending_interrupt"] is None
    calls = [call for item in completed_history["messages"] for call in item["tool_calls"]]
    assert "预算2000内" in calls[0]["output"]

    with connect(settings.db.checkpoint_url) as connection:
        attempts = connection.execute(
            sql.SQL(
                "SELECT operation, status, graph_version, finished_at FROM {}.chat_run_attempts "
                "WHERE thread_id = %s ORDER BY created_at"
            ).format(sql.Identifier(settings.db.biz_schema)),
            (uuid.UUID(thread_id),),
        ).fetchall()
    assert [(operation, status) for operation, status, _, _ in attempts] == [
        ("start", "interrupted"), ("resume", "completed"),
    ]
    assert all(version == "orchestrator-1" and finished_at is not None for _, _, version, finished_at in attempts)

    # 5. 删除会话
    deleted = client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers)
    assert deleted.status_code == 200
    assert deleted.json() == {"ok": True}


# 将读取检查点故意阻塞，验证此时已占用执行权并能在取消后释放。
@pytest.mark.asyncio
async def test_thread_reserved_before_snapshot_and_released_on_cancellation():
    thread_id = uuid.uuid4()
    snapshot_started = asyncio.Event()
    threads = AsyncMock()
    threads.require_owned.return_value = SimpleNamespace(id=thread_id)
    graph = AsyncMock()

    async def read_snapshot(config):
        snapshot_started.set()
        await asyncio.Event().wait()

    graph.aget_state.side_effect = read_snapshot
    registry = Mock()
    registry.get.return_value.graph = graph
    service = ChatService(threads, registry, RunGate())
    request = ChatStreamRequest(thread_id=thread_id, message="你好", agent_id="default")

    async def prepare():
        async with service.prepare_run(1, request):
            pass

    first = asyncio.create_task(prepare())
    await asyncio.wait_for(snapshot_started.wait(), timeout=2)
    try:
        with pytest.raises(ThreadBusyError):
            await prepare()
    finally:
        first.cancel()
        with pytest.raises(asyncio.CancelledError):
            await first

    graph.aget_state.side_effect = None
    graph.aget_state.return_value = None
    await prepare()


# 模拟并行人工输入，分次提交卡片且恢复原轮次挂载与模型设置。
@pytest.mark.asyncio
async def test_parallel_questions_resume_one_card_at_a_time():
    models = {"router": "routing-model", "default_chat": "response-model"}

    def ask_budget(state, runtime: Runtime[AgentRuntimeContext]):
        reply = interrupt({"kind": "input", "title": "预算"})
        assert runtime.context.models == models
        return {"messages": [AIMessage(content="预算=" + reply["data"]["text"])]}

    def ask_city(state):
        reply = interrupt({"kind": "input", "title": "城市"})
        return {"messages": [AIMessage(content="城市=" + reply["data"]["text"])]}

    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)
    for name, node in (("budget", ask_budget), ("city", ask_city)):
        builder.add_node(name, node)
        builder.add_edge(START, name)
    graph = builder.compile(checkpointer=MemorySaver())
    registry = AgentRegistry()
    registry.register(AgentSpec(agent_id="parallel", name="问答", description="", graph=graph))
    registry.register(AgentSpec(agent_id="next_agent", name="下一轮助手", description="", graph=graph))
    thread = SimpleNamespace(id=uuid.uuid4(), user_id=1, title_source="user")
    threads = AsyncMock()
    threads.require_owned.return_value = thread
    service = ChatService(threads, registry, RunGate())
    config = {"configurable": {"thread_id": str(thread.id)}}
    original_kb = uuid.uuid4()
    await graph.ainvoke({
        "messages": [],
        "run_context": {"agent_id": "parallel", "kb_ids": [str(original_kb)], "models": models},
    }, config=config)
    replies = {"预算": "100", "城市": "杭州"}
    for remaining in (1, 0):
        pending = extract_pending_interrupt(await graph.aget_state(config))
        assert pending is not None
        request = ChatResumeRequest(
            thread_id=thread.id, agent_id="next_agent", interrupt_id=pending.interrupt_id,
            decision={"action": "input", "data": {"text": replies.pop(pending.title)}},
        )
        async with service.prepare_run(1, request) as (selected_graph, owned, prepared):
            assert prepared.agent_id == "parallel"
            assert prepared.kb_ids == [original_kb]
            assert prepared.models == models
            events = [event async for event in service.stream_run(selected_graph, owned, prepared)]
        assert events[-1].event == "done"
        status = "interrupted" if remaining else "completed"
        assert events[-1].data["status"] == status

    snapshot = await graph.aget_state(config)
    assert extract_pending_interrupt(snapshot) is None
    assert {m.content for m in snapshot.values["messages"]} == {"预算=100", "城市=杭州"}
