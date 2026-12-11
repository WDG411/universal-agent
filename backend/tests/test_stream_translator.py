# 验证 SDK 事件到公开事件的翻译。重要规则包括内部输出过滤、实时逐 Token 直出、工具去重与回复后异步合规替换。

import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4  # 生成独立的随机标识。

from langchain_core.messages import AIMessage, AIMessageChunk, HumanMessage, RemoveMessage, ToolMessage
import pytest

from app.modules.runs.engine.history import CheckpointHistory
from app.modules.runs.engine.schemas import ReviewDecision
from app.modules.runs.compliance_coordinator import PostReplyComplianceCoordinator
from app.modules.runs.engine.stream import GraphEventTranslator, classify_execution_error


# 将事件对象转成简单元组，方便对输出顺序与载荷作精确比较。
def _decode_events(events):  # 将事件对象转成简单元组，方便对输出顺序与载荷作精确比较。
    return [(e.event, e.data) for e in events]  # 返回逐项生成的列表。


# 检测节点起止与流式静默策略，内部路由结果不能当作公开分片，正常回复直接实时推送。
def test_translator_node_lifecycle_and_nostream_filtering():
    """验证节点切换成对产出 node_start / node_end，过滤内部模型分片，并实时推送非临时 token"""
    translator = GraphEventTranslator(run_id="r1", thread_id=uuid4())

    # 1. 带 nostream 标签的路由模型分片应被静默忽略
    silent = list(
        translator.handle_chunk(
            (),
            "messages",
            (AIMessageChunk(content='{"branch":"normal"}', id="m_silent"), {"tags": ["nostream"], "langgraph_node": "route_node"}),
        )
    )
    assert silent == []
    # 某些 Provider 的结构化输出不会带上 nostream 标签，由节点来源兜底拦截。
    for node_name in ("route_node", "review_node"):
        chunks = translator.handle_chunk(
            (), "messages",
            (AIMessageChunk(content='{"branch":"normal"}'), {"langgraph_node": node_name}),
        )
        assert list(chunks) == []

    # 2. tasks 发起阶段，messages 直接逐 Token 推送正文（provisional=False）。
    namespace = ("normal:abc",)
    start = list(translator.handle_chunk(namespace, "tasks", {
        "id": "task-1", "name": "model", "input": {"private": "hidden"},
    }))
    events = _decode_events(
        translator.handle_chunk(
            ("normal:abc",),
            "messages",
            (AIMessageChunk(content="你好", id="m1"), {"langgraph_node": "model"}),
        )
    )
    end = list(translator.handle_chunk(namespace, "tasks", {
        "id": "task-1", "name": "model", "result": {"private": "hidden"},
    }))
    assert _decode_events(start) == [
        ("node_start", {"run_id": "r1", "node": "normal.model", "task_id": "task-1"}),
    ]
    assert _decode_events(end) == [
        ("node_end", {"run_id": "r1", "node": "normal.model", "task_id": "task-1"}),
    ]
    assert events == [
        ("token", {"run_id": "r1", "message_id": "m1", "content": "你好", "provisional": False}),
    ]


# 覆盖重复子图汇总、工具调用与结果归并，以及审核撤回并替换消息。
def test_translator_singledispatch_dedup_and_draft_removal():
    """验证单分派消息转换：工具调用/结果去重、子图汇总包防重，以及 RemoveMessage 撤回草稿"""
    translator = GraphEventTranslator(run_id="r2", thread_id=uuid4())

    # 先流式输出一条草稿消息 m_draft
    list(
        translator.handle_chunk(
            ("normal:1",),
            "messages",
            (AIMessageChunk(content="违规草稿", id="m_draft"), {"langgraph_node": "model"}),
        )
    )

    list(translator.handle_chunk(("normal:1",), "updates", {"model": {"messages": [
        AIMessage(content="违规草稿", id="m_draft"),
    ]}}))

    # 子图内部发出工具调用与结果
    ai_tc = AIMessage(
        content="我会先检索资料。",
        id="m_tc",
        tool_calls=[{"id": "tc_1", "name": "search_knowledge_base", "args": {"query": "连接池"}}],
    )
    tool_msg = ToolMessage(content="未找到匹配资料", id="tm_1", tool_call_id="tc_1", name="search_knowledge_base")

    sub_events = _decode_events([
        *translator.handle_chunk(("normal:1",), "updates", {"model": {"messages": [ai_tc]}}),
        *translator.handle_chunk(("normal:1",), "updates", {"tools": {"messages": [tool_msg]}}),
        # 父图收到子图整体历史汇总包时应自动跳过，不重复发送 tool_call / tool_result
        *translator.handle_chunk((), "updates", {"normal": {"messages": [ai_tc, tool_msg]}}),
    ])
    tool_call_events = [e for e in sub_events if e[0] == "tool_call"]
    tool_result_events = [e for e in sub_events if e[0] == "tool_result"]
    assert all(event != "answer" for event, _ in sub_events)
    assert len(tool_call_events) == 1
    assert tool_call_events[0][1]["message_id"] == "m_tc"
    assert len(tool_result_events) == 1

    review_events = _decode_events(
        translator.handle_chunk(
            (),
            "updates",
            {
                "review_node": {
                    "messages": [
                        RemoveMessage(id="m_draft"),
                        RemoveMessage(id="never_streamed"),
                        AIMessage(id="review_blocked_1", content="当前回复因触发系统合规规则已被拦截，无法展示。"),
                    ]
                }
            },
        )
    )
    assert review_events == [
        ("message_remove", {"run_id": "r2", "message_id": "m_draft"}),
        ("answer", {"run_id": "r2", "message_id": "review_blocked_1", "content": "当前回复因触发系统合规规则已被拦截，无法展示。"}),
    ]


@pytest.mark.asyncio
async def test_post_reply_compliance_runs_after_stream_finishes_and_notifies_violation():
    """验证流式输出完整结束并立刻返回 done 后，后台审核对完整正文判定违规、回写检查点并通知前端替换卡片。"""
    emitted_chunks = 0
    chunk_text = "测试流式输出片段。"

    async def fake_astream(*_args, **_kwargs):
        nonlocal emitted_chunks
        for _ in range(3):
            emitted_chunks += 1
            yield (
                ("normal:1",),
                "messages",
                (AIMessageChunk(content=chunk_text, id="m_stream"), {"langgraph_node": "model"}),
            )

    seen_candidates: list[str] = []

    async def fake_review(*, candidate_text: str, **_kwargs):
        seen_candidates.append(candidate_text)
        return ReviewDecision(
            passed=False,
            comment="命中网络安全红线",
            violated_rules=["网络安全条款"],
            replacement_reply="该内容违反网络安全规则，已中断展示",
        )

    snapshot = SimpleNamespace(
        tasks=(),
        next=(),
        values={
            "messages": [HumanMessage(id="u1", content="测试"), AIMessage(id="m_stream", content=chunk_text * 3)],
            "review_passed": True,
        },
    )
    graph = SimpleNamespace(
        astream=fake_astream,
        aget_state=AsyncMock(return_value=snapshot),
        aupdate_state=AsyncMock(),
    )
    spawned: list[asyncio.Task[None]] = []
    pushed: list[dict] = []

    async def on_violation(_tid, _rid, payload):
        pushed.append(payload)

    thread_id = uuid4()
    translator = GraphEventTranslator(run_id="r_post", thread_id=thread_id)
    events = [
        event async for event in translator.stream(
            graph=graph,
            graph_input={"messages": [HumanMessage(id="u1", content="测试")]},
            config={},
        )
    ]

    # 输出完即结束本轮，纯翻译器不触发任何写操作或后台任务
    assert emitted_chunks == 3
    assert events[-1].event == "done"
    assert events[-1].data["status"] == "completed"
    assert translator.summary is not None
    assert translator.summary.reply_text == chunk_text * 3
    assert translator.summary.final_message_id == "m_stream"
    graph.aupdate_state.assert_not_called()

    coordinator = PostReplyComplianceCoordinator(
        spawn_task=lambda coro: (t := asyncio.create_task(coro), spawned.append(t))[0],
    )
    coordinator.schedule(
        graph=graph,
        config={},
        summary=translator.summary,
        snapshot=translator.last_snapshot,
        review_strategy=fake_review,
        incoming_user_message=HumanMessage(id="u1", content="测试"),
        on_compliance_violation=on_violation,
    )
    assert len(spawned) == 1
    await coordinator.wait_all()

    # 审核只执行一次，且审核的是完整回复正文
    assert seen_candidates == [chunk_text * 3]
    assert len(pushed) == 1
    assert pushed[0]["message_id"] == "m_stream"
    assert pushed[0]["blocked_message_id"] == "m_stream"
    assert pushed[0]["violated_rules"] == ["网络安全条款"]
    assert pushed[0]["notice"] == "该内容违反网络安全规则，已中断展示"


# 模型只发送完整更新时仍要发布一次正文，重复更新不应造成多条答案。
def test_complete_message_sends_body_once_without_token_chunks():
    translator = GraphEventTranslator(run_id="fallback", thread_id=uuid4())
    update = {"fallback": {"messages": [AIMessage(content="请补充问题", id="reply")]}}
    emitted = [
        event for _ in range(2)
        for event in translator.handle_chunk((), "updates", update) if event.event == "answer"
    ]
    assert len(emitted) == 1
    assert emitted[0].data["content"] == "请补充问题"


@pytest.mark.asyncio
async def test_voice_uses_final_answer_from_completed_turn():
    thread_id = uuid4()
    translator = GraphEventTranslator(run_id="voice", thread_id=thread_id)
    completed_user = HumanMessage(id="user", content="你好", additional_kwargs={"turn_duration_ms": 100})
    draft = AIMessage(id="draft", content="等待修订的回复")
    final = AIMessage(id="final", content="最终回复")
    unfinished_user = HumanMessage(id="next-user", content="继续")
    unfinished = AIMessage(id="unfinished", content="仍待审核")
    snapshot = SimpleNamespace(
        tasks=(), next=(), values={"messages": [completed_user, draft, final], "review_passed": True},
    )
    graph = SimpleNamespace(aget_state=AsyncMock(return_value=snapshot))
    history = CheckpointHistory(SimpleNamespace(graph=graph))

    events = await translator.finalize(graph, {})
    assert events[-1].data["final_message_id"] == "final"
    assert await history.get_completed_reply(thread_id, "final") == "最终回复"
    assert await history.get_completed_reply(thread_id, "draft") is None

    snapshot.values = {"messages": [completed_user, final, unfinished_user, unfinished], "review_passed": False}
    events = await translator.finalize(graph, {})
    assert "final_message_id" not in events[-1].data
    assert await history.get_completed_reply(thread_id, "unfinished") is None
    assert await history.get_completed_reply(thread_id, "final") == "最终回复"


def test_classify_execution_error_maps_quota_auth_and_unsupported_requests():
    quota_err = RuntimeError("Error code: 403 - AllocationQuota.FreeTierOnly")
    code, msg = classify_execution_error(quota_err)
    assert code == "MODEL_QUOTA_EXHAUSTED"
    assert "免费额度已用尽" in msg

    auth_err = RuntimeError("Error code: 401 - invalid_api_key sk-secret123456789")
    code, msg = classify_execution_error(auth_err)
    assert code == "MODEL_AUTH_ERROR"
    assert "sk-secret123456789" not in msg
    assert "[REDACTED]" in msg

    unsupported_err = RuntimeError("Error code: 400 - tools is not supported for this model")
    code, _ = classify_execution_error(unsupported_err)
    assert code == "MODEL_UNSUPPORTED_REQUEST"
