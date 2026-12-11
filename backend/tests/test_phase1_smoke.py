# 覆盖真实 HTTP 生命周期、权限、会话、流式交互与执行记录。可控图替身让 HITL 顺序可重复。

import asyncio  # 使用 Python 异步任务与事件循环。
import sys  # 读取操作系统标识及模块运行环境。
import uuid  # 引入 uuid，供下文使用。
from types import SimpleNamespace  # 引入 SimpleNamespace，供下文使用。
from unittest.mock import AsyncMock  # 模拟协程并记录等待参数。

from fastapi.testclient import TestClient  # 引入 TestClient，供下文使用。
from langchain_core.messages import AIMessage  # 识别或构造模型消息。
from langgraph.checkpoint.memory import MemorySaver  # 引入 MemorySaver，供下文使用。
from langgraph.graph import START, StateGraph  # 声明 LangGraph 的状态与节点拓扑。
from langgraph.prebuilt import ToolNode  # 引入 ToolNode，供下文使用。
from langgraph.runtime import Runtime  # 接收节点运行时注入的上下文。
from langgraph.types import interrupt  # 引入 interrupt，供下文使用。
from psycopg import connect, sql  # 引入供本文件共用的 connect、sql。
import pytest  # 声明测试用例、断言辅助和 fixtures。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.modules.runs.engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from app.modules.runs.engine.serialization import extract_pending_interrupt  # 从持久状态中提取未决的人机交互。
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState, WorkflowModelDefaults
from app.modules.runs.engine.tools import ask_human  # 引入 ask_human，供下文使用。
from app.main import app  # 引入 app，供下文使用。
from app.modules.runs.exceptions import ThreadBusyError  # 引入 ThreadBusyError，供下文使用。
from app.modules.runs.concurrency import RunGate  # 创建会话执行权守卫。
from app.modules.runs.schemas import ChatResumeRequest, ChatStreamRequest  # 引入供本文件共用的 ChatResumeRequest、ChatStreamRequest。
from app.modules.runs.service import ChatService  # 引入 ChatService，供下文使用。


if sys.platform == "win32":  # 仅当条件成立时执行：sys的 platform等于「win32」。
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())  # 调用 set_event_loop_policy 处理当前值。


# 将工具调用构造成稳定图节点，以真实 interrupt 和恢复路径模拟暂停。
def _build_hitl_tool_test_graph(checkpointer):  # 将工具调用构造成稳定图节点，以真实 interrupt 和恢复路径模拟暂停。
    """直接用通用的 ask_human 工具构建测试图，验证工具内 interrupt() 与 resume 全闭环"""
    def trigger_ask_human(state: AgentState):  # 声明 trigger_ask_human 入口，具体输入和返回值由签名约束。
        return {  # 返回键值映射。
            "messages": [  # 将消息序列加入当前映射。
                AIMessage(  # 为返回值组装当前分项。
                    content="",  # 提供正文内容。
                    tool_calls=[  # 为调用传入 tool_calls。
                        {  # 为返回值组装当前分项。
                            "id": "tc_ask_1",  # 将id加入当前映射。
                            "name": "ask_human",  # 将name加入当前映射。
                            "args": {  # 将调用参数加入当前映射。
                                "title": "选择旅行偏好",  # 将展示标题加入当前映射。
                                "question": "你更喜欢哪种周末旅行节奏？",  # 将question加入当前映射。
                                "options": ["轻松休闲", "深度徒步"],  # 将options加入当前映射。
                                "multi_select": True,  # 将multi_select加入当前映射。
                            },  # 结束当前键值映射。
                        }  # 结束当前键值映射。
                    ],  # 结束当前集合。
                )  # 结束 AIMessage 的参数列表。
            ]  # 结束当前集合。
        }  # 结束当前键值映射。

    builder = StateGraph(AgentState)  # 创建 StateGraph 实例，结果存入builder。
    builder.add_node("trigger", trigger_ask_human)  # 登记一个图节点。
    builder.add_node("tools", ToolNode([ask_human]))  # 登记一个图节点。
    builder.add_edge(START, "trigger")  # 登记图节点之间的执行边。
    builder.add_edge("trigger", "tools")  # 登记图节点之间的执行边。
    parent = StateGraph(AgentState)  # 创建 StateGraph 实例，结果存入parent。
    parent.add_node("normal", builder.compile())  # 登记一个图节点。
    parent.add_edge(START, "normal")  # 登记图节点之间的执行边。
    return parent.compile(checkpointer=checkpointer)  # 返回编译图并配置持久化。


# 使用真实 PostgreSQL 检查点替换执行图，验证单入口的中断和恢复。
@pytest.fixture(scope="module")  # 由 pytest 应用用例的 fixture 或异步执行标记。
def client():  # 声明 client 入口，具体输入和返回值由签名约束。
    with TestClient(app) as test_client:  # 在受控上下文中创建 TestClient 实例，退出时自动清理。
        graph = _build_hitl_tool_test_graph(test_client.app.state.checkpointer)  # _build_hitl_tool_test_graph 的结果，结果存入已编译主图。
        test_client.app.state.execution = RunExecution(graph)  # 包装主图执行和流式翻译能力，结果存入test_client.app.state.execution。
        yield test_client  # 向上游逐条交付产生的数据或事件。


# 确认应用已完成启动，健康探针返回稳定响应。
def test_health(client: TestClient):  # 确认应用已完成启动，健康探针返回稳定响应。
    res = client.get("/health")  # 查找指定键并允许按默认值处理缺失，结果存入res。
    assert res.status_code == 200  # 验证HTTP 状态码等于200。
    assert res.json() == {"status": "ok"}  # 验证json 的结果等于键值映射。


# 用户级入库通知订阅也必须验证访问令牌。
def test_knowledge_events_requires_authentication(client: TestClient):  # 用户级入库通知订阅也必须验证访问令牌。
    response = client.get("/api/knowledge/events")  # 查找指定键并允许按默认值处理缺失，结果存入HTTP 响应。
    assert response.status_code == 401  # 验证HTTP 状态码等于401。


# 串起注册登录、会话 CRUD、任务挂起、刷新历史、继续执行与尝试记录。
def test_auth_and_thread_crud_and_hitl_flow(client: TestClient, configure_ollama_catalog):  # 串起注册登录、会话 CRUD、任务挂起、刷新历史、继续执行与尝试记录。
    # 1. 未认证访问应返回 401
    unauth = client.get("/api/chat-thread/list")  # 查找指定键并允许按默认值处理缺失，结果存入unauth。
    assert unauth.status_code == 401  # 验证HTTP 状态码等于401。
    assert unauth.json()["code"] == "UNAUTHORIZED"  # 验证json 的结果中指定的项等于「UNAUTHORIZED」。

    # 2. 注册 & 重复注册 409 & 登录获取 JWT
    username = f"tester_{uuid.uuid4().hex[:8]}"  # 设置username。
    reg = client.post("/api/auth/register", json={"username": username, "password": "password123"})  # post 的结果，结果存入reg。
    assert reg.status_code == 200  # 验证HTTP 状态码等于200。
    assert reg.json()["username"] == username  # 验证json 的结果中指定的项等于username。

    dup_reg = client.post("/api/auth/register", json={"username": username, "password": "password123"})  # post 的结果，结果存入dup_reg。
    assert dup_reg.status_code == 409  # 验证HTTP 状态码等于409。
    assert dup_reg.json()["code"] == "USERNAME_ALREADY_EXISTS"  # 验证json 的结果中指定的项等于「USERNAME_ALREADY_EXISTS」。

    login = client.post("/api/auth/login", json={"username": username, "password": "password123"})  # post 的结果，结果存入login。
    assert login.status_code == 200  # 验证HTTP 状态码等于200。
    token = login.json()["access_token"]  # 设置token。
    headers = {"Authorization": f"Bearer {token}"}  # 设置headers。

    me = client.get("/api/auth/me", headers=headers)  # 查找指定键并允许按默认值处理缺失，结果存入me。
    assert me.status_code == 200  # 验证HTTP 状态码等于200。
    assert me.json()["username"] == username  # 验证json 的结果中指定的项等于username。

    configure_ollama_catalog(client, headers)

    # 模型目录保持可用，兼容 Agent 列表已移除。
    assert client.get("/api/meta/agents", headers=headers).status_code == 404  # 验证HTTP 状态码等于404。
    models_res = client.get("/api/meta/models", headers=headers)  # 查找指定键并允许按默认值处理缺失，结果存入models_res。
    assert models_res.status_code == 200  # 验证HTTP 状态码等于200。
    assert len(models_res.json()["loaded_models"]) >= 1  # 验证统计元素数量至少为1。
    roles = {role["role"]: role for role in models_res.json()["role_options"]}  # 设置roles。
    assert [role for role, option in roles.items() if option["group"] == "graph"] == [  # 验证逐项生成的列表等于有序列表。
        "router", "chitchat", "normal", "reviewer",  # 提供当前调用所需的文本或标识。
    ]  # 结束当前集合。
    assert {role for role, option in roles.items() if option["group"] == "knowledge"} == {  # 验证此处表达式的结果等于去重集合。
        "query_expansion", "embedding", "rerank",  # 提供当前调用所需的文本或标识。
    }  # 结束当前集合。
    assert roles["embedding"]["kind"] == "embedding"  # 验证roles中指定的项中指定的项等于「embedding」。
    assert roles["embedding"]["default_model"] in roles["embedding"]["models"]  # 验证roles中指定的项中指定的项属于roles中指定的项中指定的项。

    # 3. 会话 CRUD
    created = client.post("/api/chat-thread/create", json={"title": "Phase1 测试会话"}, headers=headers)  # post 的结果，结果存入created。
    assert created.status_code == 200  # 验证HTTP 状态码等于200。
    thread_id = created.json()["thread_id"]  # 设置会话 ID。

    invalid_model = client.post(  # post 的结果，结果存入invalid_model。
        "/api/chat/stream", headers=headers,  # 为调用传入 headers。
        json={  # 为调用传入 json。
            "thread_id": thread_id, "message": "你好",  # 将会话 ID加入当前映射。
            "models": {"router": roles["embedding"]["default_model"]},  # 将models加入当前映射。
        },  # 结束当前键值映射。
    )  # 结束 client.post 的参数列表。
    assert invalid_model.status_code == 422  # 验证HTTP 状态码等于422。
    assert invalid_model.json()["code"] == "INVALID_ROLE_MODEL"  # 验证json 的结果中指定的项等于「INVALID_ROLE_MODEL」。

    listed = client.get("/api/chat-thread/list", headers=headers)  # 查找指定键并允许按默认值处理缺失，结果存入listed。
    assert listed.status_code == 200  # 验证HTTP 状态码等于200。
    assert any(item["thread_id"] == thread_id for item in listed.json())  # 验证any 的结果满足本用例的预期。

    renamed = client.post(  # post 的结果，结果存入renamed。
        "/api/chat-thread/rename",  # 附加这行文字到当前模板或固定值。
        json={"thread_id": thread_id, "title": "重命名后的会话"},  # 为调用传入 json。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.post 的参数列表。
    assert renamed.status_code == 200  # 验证HTTP 状态码等于200。
    assert renamed.json()["title"] == "重命名后的会话"  # 验证json 的结果中指定的项等于「重命名后的会话」。

    msgs = client.get(  # 查找指定键并允许按默认值处理缺失，结果存入msgs。
        "/api/chat-thread/messages",  # 附加这行文字到当前模板或固定值。
        params={"thread_id": thread_id},  # 为调用传入 params。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.get 的参数列表。
    assert msgs.status_code == 200  # 验证HTTP 状态码等于200。
    assert msgs.json()["pending_interrupt"] is None  # 验证json 的结果中指定的项指向空值。

    state = client.get(  # 查找指定键并允许按默认值处理缺失，结果存入图状态。
        "/api/chat-thread/state",  # 附加这行文字到当前模板或固定值。
        params={"thread_id": thread_id},  # 为调用传入 params。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.get 的参数列表。
    assert state.status_code == 200  # 验证HTTP 状态码等于200。
    assert state.json()["thread_id"] == thread_id  # 验证json 的结果中指定的项等于会话 ID。

    # 4. 通用 ask_human 工具触发中断 -> 查询历史带回 pending_interrupt -> 直接发消息 409 -> resume 恢复完成
    stream_res = client.post(  # post 的结果，结果存入stream_res。
        "/api/chat/stream",  # 附加这行文字到当前模板或固定值。
        json={"thread_id": thread_id, "message": "帮我规划周末旅行"},  # 为调用传入 json。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.post 的参数列表。
    assert stream_res.status_code == 200  # 验证HTTP 状态码等于200。
    assert "event: tool_call" in stream_res.text  # 验证「event: tool_call」属于stream_res的 text。
    assert "event: node_start" in stream_res.text  # 验证「event: node_start」属于stream_res的 text。
    assert "event: node_end" in stream_res.text  # 验证「event: node_end」属于stream_res的 text。
    assert '"node": "normal.tools"' in stream_res.text  # 验证「"node": "normal.tools"」属于stream_res的 text。
    assert '"task_id":' in stream_res.text  # 验证「"task_id":」属于stream_res的 text。
    assert "event: interrupt" in stream_res.text  # 验证「event: interrupt」属于stream_res的 text。
    # 验证「"status": "interrupted"」属于stream_res的 text或「"status":"interrupted"」属于stream_re…。
    assert '"status": "interrupted"' in stream_res.text or '"status":"interrupted"' in stream_res.text

    # 模拟页面刷新：从 /messages 拉回挂起中断项并拿到动态 interrupt_id
    pending_res = client.get(  # 查找指定键并允许按默认值处理缺失，结果存入pending_res。
        "/api/chat-thread/messages",  # 附加这行文字到当前模板或固定值。
        params={"thread_id": thread_id},  # 为调用传入 params。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.get 的参数列表。
    assert pending_res.status_code == 200  # 验证HTTP 状态码等于200。
    pending = pending_res.json()["pending_interrupt"]  # 设置尚未处理的中断。
    assert pending is not None  # 验证尚未处理的中断不指向空值。
    assert pending["kind"] == "input"  # 验证尚未处理的中断中指定的项等于「input」。
    assert pending["payload"]["options"] == ["轻松休闲", "深度徒步"]  # 验证尚未处理的中断中指定的项中指定的项等于有序列表。
    calls = [call for item in pending_res.json()["messages"] for call in item["tool_calls"]]  # 设置calls。
    assert [(call["name"], call["output"]) for call in calls] == [("ask_human", None)]  # 验证逐项生成的列表等于有序列表。

    conflict_res = client.post(  # post 的结果，结果存入conflict_res。
        "/api/chat/stream",  # 附加这行文字到当前模板或固定值。
        json={"thread_id": thread_id, "message": "绕过中断直接发消息"},  # 为调用传入 json。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.post 的参数列表。
    assert conflict_res.status_code == 409  # 验证HTTP 状态码等于409。
    assert conflict_res.json()["code"] == "THREAD_INTERRUPTED"  # 验证json 的结果中指定的项等于「THREAD_INTERRUPTED」。

    resume_res = client.post(  # post 的结果，结果存入resume_res。
        "/api/chat/resume",  # 附加这行文字到当前模板或固定值。
        json={  # 为调用传入 json。
            "thread_id": thread_id,  # 将会话 ID加入当前映射。
            "interrupt_id": pending["interrupt_id"],  # 将待恢复中断 ID加入当前映射。
            "decision": {"action": "input", "data": {"selected": ["轻松休闲"], "text": "预算2000内"}},  # 将结构化决定加入当前映射。
        },  # 结束当前键值映射。
        headers=headers,  # 为调用传入 headers。
    )  # 结束 client.post 的参数列表。
    assert resume_res.status_code == 200  # 验证HTTP 状态码等于200。
    assert "event: tool_result" in resume_res.text  # 验证「event: tool_result」属于resume_res的 text。
    assert "轻松休闲" in resume_res.text  # 验证「轻松休闲」属于resume_res的 text。
    # 验证「"status": "completed"」属于resume_res的 text或「"status":"completed"」属于resume_res的 t…。
    assert '"status": "completed"' in resume_res.text or '"status":"completed"' in resume_res.text
    completed_history = client.get(  # json 的结果，结果存入completed_history。
        "/api/chat-thread/messages",  # 附加这行文字到当前模板或固定值。
        params={"thread_id": thread_id},  # 为调用传入 params。
        headers=headers,  # 为调用传入 headers。
    ).json()  # 补全当前多行表达式的组成项。
    assert completed_history["pending_interrupt"] is None  # 验证completed_history中指定的项指向空值。
    calls = [call for item in completed_history["messages"] for call in item["tool_calls"]]  # 设置calls。
    assert "预算2000内" in calls[0]["output"]  # 验证「预算2000内」属于calls中指定的项中指定的项。

    with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
        attempts = connection.execute(  # fetchall 的结果，结果存入attempts。
            "SELECT operation, status, graph_version, finished_at FROM conversation.run_attempts "  # 附加这行文字到当前模板或固定值。
            "WHERE thread_id = %s ORDER BY created_at",  # 附加这行文字到当前模板或固定值。
            (uuid.UUID(thread_id),),  # 使用uuid作为当前表达式的输入。
        ).fetchall()  # 补全当前多行表达式的组成项。
    assert [(operation, status) for operation, status, _, _ in attempts] == [  # 验证逐项生成的列表等于有序列表。
        ("start", "interrupted"), ("resume", "completed"),  # 提供当前调用所需的文本或标识。
    ]  # 结束当前集合。
    assert all(version == "orchestrator-3" and finished_at is not None for _, _, version, finished_at in attempts)

    # 5. 删除会话
    deleted = client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers)  # post 的结果，结果存入deleted。
    assert deleted.status_code == 200  # 验证HTTP 状态码等于200。
    assert deleted.json() == {"ok": True}  # 验证json 的结果等于键值映射。
    with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
        assert connection.execute(  # 验证fetchone 的结果等于有序元组。
            "SELECT count(*) FROM conversation.run_attempts WHERE thread_id = %s", (uuid.UUID(thread_id),),  # 使用uuid作为当前表达式的输入。
        ).fetchone() == (0,)  # 使用固定值明确本项参数。
        for table in ("checkpoints", "checkpoint_blobs", "checkpoint_writes"):  # 逐项处理有序元组中的 table。
            assert connection.execute(  # 验证fetchone 的结果等于有序元组。
                sql.SQL("SELECT count(*) FROM checkpoint.{} WHERE thread_id = %s").format(sql.Identifier(table)),  # 使用sql作为当前表达式的输入。
                (thread_id,),  # 使用会话 ID作为当前表达式的输入。
            ).fetchone() == (0,)  # 使用固定值明确本项参数。


# 将读取检查点故意阻塞，验证此时已占用执行权并能在取消后释放。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 thread reserved before snapshot and released on cancellation 场景。
async def test_thread_reserved_before_snapshot_and_released_on_cancellation(monkeypatch):
    catalog = SimpleNamespace(list_models=lambda: ["ready"], resolve_role=lambda _: "ready")
    monkeypatch.setattr("app.modules.runs.service.get_user_catalog", AsyncMock(return_value=catalog))
    thread_id = uuid.uuid4()  # 生成独立的随机标识，结果存入会话 ID。
    snapshot_started = asyncio.Event()  # 创建 Event 实例，结果存入snapshot_started。
    threads = AsyncMock()  # 创建 AsyncMock 实例，结果存入threads。
    threads.require_owned.return_value = SimpleNamespace(id=thread_id)  # 创建 SimpleNamespace 实例，结果存入threads.require_owned.return_value。
    graph = AsyncMock()  # 创建 AsyncMock 实例，结果存入已编译主图。

    async def read_snapshot(config):  # 声明异步 read_snapshot 入口，具体输入和返回值由签名约束。
        snapshot_started.set()  # 设置标志或创建去重集合。
        await asyncio.Event().wait()  # 等待wait 的结果完成。

    graph.aget_state.side_effect = read_snapshot  # 设置graph.aget_state.side_effect。
    service = ChatService(threads, RunExecution(graph), RunGate())  # 创建 ChatService 实例，结果存入service。
    request = ChatStreamRequest(thread_id=thread_id, message="你好")  # 创建 ChatStreamRequest 实例，结果存入当前请求。

    async def prepare():  # 声明异步 prepare 入口，具体输入和返回值由签名约束。
        async with service.prepare_run(1, request):  # 在受控上下文中prepare_run 的结果，退出时自动清理。
            pass  # 该分支有意保持当前状态。

    first = asyncio.create_task(prepare())  # 启动独立的协程任务，结果存入first。
    await asyncio.wait_for(snapshot_started.wait(), timeout=2)  # 等待wait_for 的结果完成。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        with pytest.raises(ThreadBusyError):  # 在受控上下文中raises 的结果，退出时自动清理。
            await prepare()  # 等待prepare 的结果完成。
    finally:  # 无论任务成功、异常或取消，都执行资源收尾。
        first.cancel()  # 向异步任务发送取消信号。
        with pytest.raises(asyncio.CancelledError):  # 在受控上下文中raises 的结果，退出时自动清理。
            await first  # 等待first完成。

    graph.aget_state.side_effect = None  # 设置graph.aget_state.side_effect。
    graph.aget_state.return_value = None  # 设置graph.aget_state.return_value。
    await prepare()  # 等待prepare 的结果完成。


# 模拟并行人工输入，分次提交卡片且恢复原轮次挂载与模型设置。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_parallel_questions_resume_one_card_at_a_time(monkeypatch):
    catalog = SimpleNamespace(
        list_models=lambda: ["routing-model", "response-model"],
        resolve_role=lambda role: "routing-model" if role == "router" else "response-model",
    )
    monkeypatch.setattr("app.modules.runs.service.get_user_catalog", AsyncMock(return_value=catalog))
    models = {"router": "routing-model", "normal": "response-model"}  # 设置models。

    def ask_budget(state, runtime: Runtime[AgentRuntimeContext]):  # 声明 ask_budget 入口，具体输入和返回值由签名约束。
        reply = interrupt({"kind": "input", "title": "预算"})  # interrupt 的结果，结果存入reply。
        assert runtime.context.models == models  # 验证运行上下文的 models等于models。
        assert runtime.context.default_models is None
        return {"messages": [AIMessage(content="预算=" + reply["data"]["text"])]}  # 返回键值映射。

    def ask_city(state):  # 声明 ask_city 入口，具体输入和返回值由签名约束。
        reply = interrupt({"kind": "input", "title": "城市"})  # interrupt 的结果，结果存入reply。
        return {"messages": [AIMessage(content="城市=" + reply["data"]["text"])]}  # 返回键值映射。

    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)  # 创建 StateGraph 实例，结果存入builder。
    for name, node in (("budget", ask_budget), ("city", ask_city)):  # 逐项处理有序元组中的 有序元组。
        builder.add_node(name, node)  # 登记一个图节点。
        builder.add_edge(START, name)  # 登记图节点之间的执行边。
    graph = builder.compile(checkpointer=MemorySaver())  # 编译图并配置持久化，结果存入已编译主图。
    thread = SimpleNamespace(id=uuid.uuid4(), user_id=1, title_source="user")  # 创建 SimpleNamespace 实例，结果存入会话记录。
    threads = AsyncMock()  # 创建 AsyncMock 实例，结果存入threads。
    threads.require_owned.return_value = thread  # 设置threads.require_owned.return_value。
    service = ChatService(threads, RunExecution(graph), RunGate())  # 创建 ChatService 实例，结果存入service。
    config = {"configurable": {"thread_id": str(thread.id)}}  # 设置执行配置。
    original_kb = uuid.uuid4()  # 生成独立的随机标识，结果存入original_kb。
    await graph.ainvoke({  # 等待异步运行组件并等待结构化结果完成。
        "messages": [],  # 将消息序列加入当前映射。
        "run_context": {"kb_ids": [str(original_kb)], "models": models},  # 将run_context加入当前映射。
    }, config=config)  # 提供执行配置。
    replies = {"预算": "100", "城市": "杭州"}  # 设置replies。
    for remaining in (1, 0):  # 逐项处理有序元组中的 remaining。
        pending = extract_pending_interrupt(await graph.aget_state(config))  # 从持久状态中提取未决的人机交互，结果存入尚未处理的中断。
        assert pending is not None  # 验证尚未处理的中断不指向空值。
        request = ChatResumeRequest(  # 创建 ChatResumeRequest 实例，结果存入当前请求。
            thread_id=thread.id, interrupt_id=pending.interrupt_id,  # 提供会话 ID。
            decision={"action": "input", "data": {"text": replies.pop(pending.title)}},  # 提供结构化决定。
        )  # 结束 ChatResumeRequest 的参数列表。
        async with service.prepare_run(1, request) as (selected_graph, owned, prepared):  # 在受控上下文中prepare_run 的结果，退出时自动清理。
            assert prepared.kb_ids == [original_kb]  # 验证知识库 ID 列表等于有序列表。
            assert prepared.models == models  # 验证prepared的 models等于models。
            events = [event async for event in service.stream_run(selected_graph, owned, prepared)]  # 设置events。
        assert events[-1].event == "done"  # 验证events中指定的项的 event等于「done」。
        status = "interrupted" if remaining else "completed"  # 按当前条件为当前状态选择对应值。
        assert events[-1].data["status"] == status  # 验证events中指定的项的 data中指定的项等于当前状态。

    snapshot = await graph.aget_state(config)  # 等待aget_state 的结果，结果存入snapshot。
    assert extract_pending_interrupt(snapshot) is None  # 验证从持久状态中提取未决的人机交互指向空值。
    assert {m.content for m in snapshot.values["messages"]} == {"预算=100", "城市=杭州"}  # 验证此处表达式的结果等于去重集合。


@pytest.mark.asyncio
async def test_human_resume_keeps_default_model_from_turn_start(monkeypatch):
    catalog = SimpleNamespace(list_models=lambda: ["original-model"], resolve_role=lambda _: "original-model")
    monkeypatch.setattr("app.modules.runs.service.get_user_catalog", AsyncMock(return_value=catalog))
    defaults: WorkflowModelDefaults = {"normal": "original-model"}
    resolved_models = []

    def load_defaults(user_id: int) -> WorkflowModelDefaults:
        assert user_id == 1
        return defaults

    async def ask_and_reply(_state: AgentState, runtime: Runtime[AgentRuntimeContext]):
        selection = runtime.context.model_for("normal")
        resolved_models.append(selection.model_id)
        answer = interrupt({"kind": "input", "title": "请补充"})
        return {"messages": [AIMessage(content=answer["data"]["text"])]}

    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)
    builder.add_node("ask_and_reply", ask_and_reply)
    builder.add_edge(START, "ask_and_reply")
    execution = RunExecution(builder.compile(checkpointer=MemorySaver()), model_defaults=load_defaults)
    thread = SimpleNamespace(id=uuid.uuid4(), user_id=1, title_source="user")
    threads = AsyncMock()
    threads.require_owned.return_value = thread
    service = ChatService(threads, execution, RunGate())

    async def run(request: ChatStreamRequest | ChatResumeRequest):
        async with service.prepare_run(thread.user_id, request) as (graph, owned, prepared):
            return [event async for event in service.stream_run(graph, owned, prepared)]

    start = ChatStreamRequest(thread_id=thread.id, message="先问我，再回答")
    events = await run(start)
    assert events[-1].data["status"] == "interrupted"
    pending_id = next(event.data["interrupt_id"] for event in events if event.event == "interrupt")
    defaults["normal"] = "updated-model"

    resume = ChatResumeRequest(
        thread_id=thread.id,
        interrupt_id=pending_id,
        decision={"action": "input", "data": {"text": "继续"}},
    )
    events = await run(resume)
    assert events[-1].data["status"] == "completed"
    assert resolved_models == ["original-model", "original-model"]

    events = await run(start)
    assert events[-1].data["status"] == "interrupted"
    assert resolved_models[-1] == "updated-model"
