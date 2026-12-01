# 验证标题由本轮意图调用生成，先于正文发布，并且手动标题优先。

import asyncio  # 使用 Python 异步任务与事件循环。
from contextlib import aclosing  # 引入 aclosing，供下文使用。
from types import SimpleNamespace  # 引入 SimpleNamespace，供下文使用。
from unittest.mock import AsyncMock, MagicMock, patch  # 模拟协程并记录等待参数，并在测试范围内替换外部依赖。
from uuid import uuid4  # 生成独立的随机标识。

from fastapi.testclient import TestClient  # 引入 TestClient，供下文使用。
from langchain_core.messages import AIMessage  # 识别或构造模型消息。
from langgraph.checkpoint.memory import MemorySaver  # 引入 MemorySaver，供下文使用。
from langgraph.graph import START, StateGraph  # 声明 LangGraph 的状态与节点拓扑。
import pytest  # 声明测试用例、断言辅助和 fixtures。

from app.main import app  # 引入 app，供下文使用。
from app.modules.runs.concurrency import RunGate  # 创建会话执行权守卫。
from app.modules.runs.engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from app.modules.runs.engine.router import IntentRouter  # 引入 IntentRouter，供下文使用。
from app.modules.runs.engine.schemas import RouteDecision  # 引入 RouteDecision，供下文使用。
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState  # 引入供本文件共用的 AgentRuntimeContext、AgentState。
from app.modules.runs.schemas import ChatStreamRequest  # 引入 ChatStreamRequest，供下文使用。
from app.modules.runs.service import ChatService  # 引入 ChatService，供下文使用。


def build_title_test_graph(reply):  # 声明 build_title_test_graph 入口，具体输入和返回值由签名约束。
    # 用真实意图节点与可控回复节点保持标题生成和路由行为一致。
    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)  # 创建 StateGraph 实例，结果存入builder。
    builder.add_node("route_node", IntentRouter())  # 登记一个图节点。
    builder.add_node("normal", reply)  # 登记一个图节点。
    builder.add_node("chitchat", reply)  # 登记一个图节点。
    builder.add_edge(START, "route_node")  # 登记图节点之间的执行边。
    return builder.compile(checkpointer=MemorySaver())  # 返回编译图并配置持久化。


@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_one_intent_call_streams_title_before_reply():  # 验证 one intent call streams title before reply 场景。
    release_reply = asyncio.Event()  # 创建 Event 实例，结果存入release_reply。

    async def reply_node(_state: AgentState):  # 声明异步 reply_node 入口，具体输入和返回值由签名约束。
        await release_reply.wait()  # 等待wait 的结果完成。
        return {"messages": [AIMessage(content="已完成")]}  # 返回键值映射。

    execution = RunExecution(build_title_test_graph(reply_node))  # 包装主图执行和流式翻译能力，结果存入execution。
    thread = SimpleNamespace(id=uuid4(), user_id=1, title_source="default")  # 创建 SimpleNamespace 实例，结果存入会话记录。
    threads = AsyncMock()  # 创建 AsyncMock 实例，结果存入threads。
    threads.apply_auto_title.return_value = True  # 设置threads.apply_auto_title.return_value。
    chat = ChatService(threads, execution, RunGate())  # 创建 ChatService 实例，结果存入chat。
    request = ChatStreamRequest(thread_id=thread.id, message="帮我规划旅行", models={"router": "intent-model"})  # 创建 ChatStreamRequest 实例，结果存入当前请求。
    model = MagicMock()  # 创建 MagicMock 实例，结果存入模型客户端。
    classify = AsyncMock(return_value=RouteDecision(branch="normal", reason="制定计划", title="《旅行规划》。"))  # 创建 AsyncMock 实例，结果存入classify。
    model.with_structured_output.return_value.ainvoke = classify  # 设置model.with_structured_output.return_value.ainvoke。

    with patch("app.modules.runs.engine.router.get_chat_model", return_value=model) as get_model:  # 在受控上下文中patch 的结果，退出时自动清理。
        async with aclosing(chat.stream_run(execution, thread, request)) as stream:  # 在受控上下文中aclosing 的结果，退出时自动清理。
            assert (await anext(stream)).event == "run_start"  # 验证等待anext 的结果的 event等于「run_start」。
            async with asyncio.timeout(3):  # 在受控上下文中timeout 的结果，退出时自动清理。
                while (event := await anext(stream)).event != "thread_title":  # 继续迭代，直到条件变化：取得等待anext 的结果并暂存的 event不同于「thread_title」。
                    assert event.event not in {"token", "answer", "done"}  # 验证event的 event不在去重集合。

            # 正文节点仍被阻塞时，侧栏标题已持久化并可由 SSE 接收。
            assert event.data["title"] == "旅行规划"  # 验证event的 data中指定的项等于「旅行规划」。
            threads.apply_auto_title.assert_awaited_once_with(thread.user_id, thread.id, "旅行规划")  # 核对仅一次异步调用且参数完整匹配。
            release_reply.set()  # 设置标志或创建去重集合。
            remaining = [event.event async for event in stream]  # 设置remaining。
            assert "answer" in remaining and remaining[-1] == "done"  # 验证「answer」属于remaining且remaining中指定的项等于「done」满足本用例的预期。

    classify.assert_awaited_once()  # 核对协程恰好被等待一次。
    get_model.assert_called_once_with("intent-model", with_fallback=False)  # 核对仅一次调用且参数完整匹配。


def test_router_error_uses_excerpt_and_manual_title_takes_precedence():  # 验证 router error uses excerpt and manual title takes precedence 场景。
    def reply_node(_state: AgentState):  # 声明 reply_node 入口，具体输入和返回值由签名约束。
        return {"messages": [AIMessage(content="好的，已收到。")]}  # 返回键值映射。

    with TestClient(app) as client:  # 在受控上下文中创建 TestClient 实例，退出时自动清理。
        client.app.state.execution = RunExecution(build_title_test_graph(reply_node))  # 包装主图执行和流式翻译能力，结果存入client.app.state.execution。
        login = {"username": f"titler_{uuid4().hex[:8]}", "password": "password123"}  # 设置login。
        client.post("/api/auth/register", json=login).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        token = client.post("/api/auth/login", json=login).json()["access_token"]  # 设置token。
        headers = {"Authorization": f"Bearer {token}"}  # 设置headers。

        created = client.post("/api/chat-thread/create", json={}, headers=headers).json()  # json 的结果，结果存入created。
        thread_id = created["thread_id"]  # 设置会话 ID。
        assert created["title"] == "新会话"  # 验证created中指定的项等于「新会话」。

        # 意图模型失败时同一条图路径仍会答复，并从首条消息生成短标题。
        with patch("app.modules.runs.engine.router.get_role_model", side_effect=RuntimeError("network error")):  # 在受控上下文中patch 的结果，退出时自动清理。
            response = client.post(  # post 的结果，结果存入HTTP 响应。
                "/api/chat/stream",  # 附加这行文字到当前模板或固定值。
                json={"thread_id": thread_id, "message": "  帮我规划   周末旅行。  "},  # 为调用传入 json。
                headers=headers,  # 为调用传入 headers。
            )  # 结束 client.post 的参数列表。
        response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        assert "event: thread_title" in response.text  # 验证「event: thread_title」属于HTTP 响应的 text。
        threads = client.get("/api/chat-thread/list", headers=headers).json()  # json 的结果，结果存入threads。
        assert next(item for item in threads if item["thread_id"] == thread_id)["title"] == "帮我规划 周末旅行"  # 验证读取迭代器中的首个匹配值中指定的项等于「帮我规划 周末旅行」。

        # 标题是否需要生成由来源字段决定，手动设为“新会话”仍然受保护。
        client.post(  # 让 HTTP 非成功响应立即导致测试失败。
            "/api/chat-thread/rename",  # 提供当前调用所需的文本或标识。
            json={"thread_id": thread_id, "title": "新会话"},  # 为调用传入 json。
            headers=headers,  # 为调用传入 headers。
        ).raise_for_status()  # 补全当前多行表达式的组成项。
        model = MagicMock()  # 创建 MagicMock 实例，结果存入模型客户端。
        classify = AsyncMock(return_value=RouteDecision(branch="normal", reason="追问", title="不应覆盖"))  # 创建 AsyncMock 实例，结果存入classify。
        model.with_structured_output.return_value.ainvoke = classify  # 设置model.with_structured_output.return_value.ainvoke。
        with patch("app.modules.runs.engine.router.get_role_model", return_value=model):  # 在受控上下文中patch 的结果，退出时自动清理。
            response = client.post(  # post 的结果，结果存入HTTP 响应。
                "/api/chat/stream",  # 附加这行文字到当前模板或固定值。
                json={"thread_id": thread_id, "message": "接着说"},  # 为调用传入 json。
                headers=headers,  # 为调用传入 headers。
            )  # 结束 client.post 的参数列表。

        response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        assert "event: thread_title" not in response.text  # 验证「event: thread_title」不在HTTP 响应的 text。
        classify.assert_awaited_once()  # 核对协程恰好被等待一次。
        prompt_messages = classify.await_args.args[0]  # 设置prompt_messages。
        assert "本轮需要标题：否" in prompt_messages[-1].content  # 验证「本轮需要标题：否」属于正文内容。
        threads = client.get("/api/chat-thread/list", headers=headers).json()  # json 的结果，结果存入threads。
        assert next(item for item in threads if item["thread_id"] == thread_id)["title"] == "新会话"  # 验证读取迭代器中的首个匹配值中指定的项等于「新会话」。
        client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
