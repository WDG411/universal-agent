# 验证 SDK 事件到公开事件的翻译。重要规则包括内部输出过滤、工具去重和正式正文发布。

from uuid import uuid4

from langchain_core.messages import AIMessage, AIMessageChunk, RemoveMessage, ToolMessage

from app.modules.runs.engine.stream import GraphStreamTranslator


# 将事件对象转成简单元组，方便对输出顺序与载荷作精确比较。
def _decode_events(events):
    return [(e.event, e.data) for e in events]


# 检测节点起止与流式静默策略，内部路由结果不能当作公开分片。
def test_translator_node_lifecycle_and_nostream_filtering():
    """验证节点切换成对产出 node_start / node_end，且自动过滤带 nostream 标签的内部模型分片"""
    translator = GraphStreamTranslator(run_id="r1", thread_id=uuid4(), agent_id="default")

    # 1. 带 nostream 标签的路由模型分片应被静默忽略
    silent = list(
        translator.handle_chunk(
            (),
            "messages",
            (AIMessageChunk(content='{"workflow":"task_agent"}', id="m_silent"), {"tags": ["nostream"], "langgraph_node": "route_node"}),
        )
    )
    assert silent == []
    # 某些 Provider 的结构化输出不会带上 nostream 标签，由节点来源兜底拦截。
    for node_name in ("route_node", "review_node"):
        chunks = translator.handle_chunk(
            (), "messages",
            (AIMessageChunk(content='{"workflow":"task_agent"}'), {"langgraph_node": node_name}),
        )
        assert list(chunks) == []

    # 2. tasks 发起阶段，messages 只负责正文。
    namespace = ("task_agent:abc",)
    start = list(translator.handle_chunk(namespace, "tasks", {
        "id": "task-1", "name": "model", "input": {"private": "hidden"},
    }))
    events = _decode_events(
        translator.handle_chunk(
            ("task_agent:abc",),
            "messages",
            (AIMessageChunk(content="你好", id="m1"), {"langgraph_node": "model"}),
        )
    )
    end = list(translator.handle_chunk(namespace, "tasks", {
        "id": "task-1", "name": "model", "result": {"private": "hidden"},
    }))
    assert _decode_events(start) == [
        ("node_start", {"run_id": "r1", "node": "task_agent.model", "task_id": "task-1"}),
    ]
    assert _decode_events(end) == [
        ("node_end", {"run_id": "r1", "node": "task_agent.model", "task_id": "task-1"}),
    ]
    assert events == [
        ("token", {"run_id": "r1", "message_id": "m1", "content": "你好", "provisional": True}),
    ]


# 覆盖重复子图汇总、工具调用与结果归并，以及审核撤回消息。
def test_translator_singledispatch_dedup_and_draft_removal():
    """验证单分派消息转换：工具调用/结果去重、子图汇总包防重，以及审核层 RemoveMessage 撤回草稿"""
    translator = GraphStreamTranslator(run_id="r2", thread_id=uuid4(), agent_id="default")

    # 先流式输出一条草稿消息 m_draft
    list(
        translator.handle_chunk(
            ("task_agent:1",),
            "messages",
            (AIMessageChunk(content="不完整草稿", id="m_draft"), {"langgraph_node": "model"}),
        )
    )

    list(translator.handle_chunk(("task_agent:1",), "updates", {"model": {"messages": [
        AIMessage(content="不完整草稿", id="m_draft"),
    ]}}))

    # 子图内部发出工具调用与结果
    ai_tc = AIMessage(
        content="我会先计算。",
        id="m_tc",
        tool_calls=[{"id": "tc_1", "name": "add_numbers", "args": {"a": 1, "b": 2}}],
    )
    tool_msg = ToolMessage(content="3", id="tm_1", tool_call_id="tc_1", name="add_numbers")

    sub_events = _decode_events([
        *translator.handle_chunk(("task_agent:1",), "updates", {"model": {"messages": [ai_tc]}}),
        *translator.handle_chunk(("task_agent:1",), "updates", {"tools": {"messages": [tool_msg]}}),
        # 父图收到子图整体历史汇总包时应自动跳过，不重复发送 tool_call / tool_result
        *translator.handle_chunk((), "updates", {"task_agent": {"messages": [ai_tc, tool_msg]}}),
    ])
    tool_call_events = [e for e in sub_events if e[0] == "tool_call"]
    tool_result_events = [e for e in sub_events if e[0] == "tool_result"]
    assert all(event != "answer" for event, _ in sub_events)
    assert len(tool_call_events) == 1
    assert tool_call_events[0][1]["message_id"] == "m_tc"
    assert len(tool_result_events) == 1

    # 审核层发出 RemoveMessage(id="m_draft") 撤回草稿 + RemoveMessage(id="never_streamed") 清理内部消息
    review_events = _decode_events(
        translator.handle_chunk(
            (),
            "updates",
            {
                "review_node": {
                    "messages": [
                        RemoveMessage(id="m_draft"),
                        RemoveMessage(id="never_streamed"),
                    ]
                }
            },
        )
    )
    assert review_events == [
        ("message_remove", {"run_id": "r2", "message_id": "m_draft"}),
    ]


# 模型只发送完整更新时仍要发布一次正文，重复更新不应造成多条答案。
def test_complete_message_sends_body_once_without_token_chunks():
    translator = GraphStreamTranslator(run_id="fallback", thread_id=uuid4(), agent_id="default")
    update = {"fallback": {"messages": [AIMessage(content="请补充问题", id="reply")]}}
    emitted = [
        event for _ in range(2)
        for event in translator.handle_chunk((), "updates", update) if event.event == "answer"
    ]
    assert len(emitted) == 1
    assert emitted[0].data["content"] == "请补充问题"
