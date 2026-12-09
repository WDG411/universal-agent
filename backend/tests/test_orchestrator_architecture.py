# 用可控策略验证图路由、模型覆盖、检索、实时流式直出与回复后非阻塞合规审核（含多轮上下文），不依赖真实模型。

import asyncio
import sys
from unittest.mock import AsyncMock, MagicMock, Mock, call
from uuid import uuid4

from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langchain_core.messages import AIMessage, HumanMessage
from langgraph.checkpoint.memory import MemorySaver
import pytest

from app.common.knowledge import RetrievedChunk
from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.modules.runs.engine.graphs.workflows import build_chitchat_workflow
from app.modules.runs.engine.history import CheckpointHistory
from app.modules.runs.engine.model_strategies import ModelIntentStrategy, ModelReviewStrategy
from app.modules.runs.engine.prompts import build_reviewer_system_prompt, load_review_policies
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval
from app.modules.runs.engine.schemas import ResumeDecision, ReviewDecision, RouteDecision
from app.modules.runs.engine.state import AgentRuntimeContext, ModelSelection
from app.modules.runs.engine.strategies import WorkflowStrategies
from app.modules.runs.engine.tools import get_default_tools


if sys.platform == "win32":
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())


class ToolCapableFakeModel(FakeMessagesListChatModel):
    def bind_tools(self, tools, **kwargs):
        return self


@pytest.mark.asyncio
async def test_compiled_workflow_resolves_default_model_on_every_call():
    first = ToolCapableFakeModel(responses=[AIMessage(content="第一模型")])
    second = ToolCapableFakeModel(responses=[AIMessage(content="第二模型")])
    resolve = Mock(side_effect=[first, second])
    graph = build_chitchat_workflow(resolve)
    resolve.assert_not_called()

    for answer in ("第一模型", "第二模型"):
        result = await graph.ainvoke(
            {"messages": [HumanMessage(content="你好")]},
            context=AgentRuntimeContext(user_id=1),
        )
        assert result["messages"][-1].content == answer

    assert resolve.call_args_list == [call("chitchat", ModelSelection(user_id=1))] * 2


def test_default_tools_exclude_legacy_demo_tools():
    assert {tool.name for tool in get_default_tools()} == {
        "ask_human", "search_knowledge_base", "report_progress",
    }


def test_rag_intent_distinguishes_attachment_scope_from_opt_out():
    assert explicitly_requests_retrieval("测试不挂载具体知识库时，是否会使用RAG，并提供引用")
    assert explicitly_requests_retrieval("查一下知识库里的报销制度")
    assert explicitly_requests_retrieval("请从知识库查询报销制度")
    assert explicitly_requests_retrieval("请在知识库中搜索报销制度")
    assert explicitly_requests_retrieval("Search my knowledge base for the expense policy.")
    assert not explicitly_requests_retrieval("Do not search my knowledge base.")
    assert not explicitly_requests_retrieval("I don't want you to search my knowledge base. Answer from memory.")
    assert not explicitly_requests_retrieval("Please do not automatically search my knowledge base.")
    assert not explicitly_requests_retrieval("What does search my knowledge base mean?")
    assert not explicitly_requests_retrieval("别自动查一下我的知识库，直接解释。")
    assert not explicitly_requests_retrieval("不使用 RAG，直接解释连接池")
    assert not explicitly_requests_retrieval("不用RAG，直接回答")
    assert not explicitly_requests_retrieval("解释什么是 RAG")


def test_reviewer_policy_loader_reads_sorted_policy_files_and_hot_reloads(tmp_path):
    (tmp_path / "README.md").write_text("说明文档不应注入", encoding="utf-8")
    (tmp_path / "_draft.md").write_text("草稿规则不应注入", encoding="utf-8")
    (tmp_path / "02_content.txt").write_text("禁止输出内部密钥。", encoding="utf-8")
    (tmp_path / "01_terms.md").write_text("遵守使用条款第一条。", encoding="utf-8")

    policies = load_review_policies(tmp_path)
    assert policies == [
        ("01_terms.md", "遵守使用条款第一条。"),
        ("02_content.txt", "禁止输出内部密钥。"),
    ]
    prompt = build_reviewer_system_prompt(tmp_path)
    assert "### 规则文件：01_terms.md" in prompt
    assert "### 规则文件：02_content.txt" in prompt
    assert "说明文档不应注入" not in prompt
    assert "草稿规则不应注入" not in prompt

    # 更新文件后无需重启即可热更新。
    (tmp_path / "02_content.txt").write_text("禁止输出内部密钥与私有地址。", encoding="utf-8")
    updated = build_reviewer_system_prompt(tmp_path)
    assert "禁止输出内部密钥与私有地址。" in updated


@pytest.mark.asyncio
async def test_no_kb_attached_disables_rag_tool_and_skips_retrieval():
    bound_tools: list[set[str]] = []
    recorded_prompts: list[str] = []

    class ToolAndPromptRecordingModel(ToolCapableFakeModel):
        def bind_tools(self, tools, **kwargs):
            bound_tools.append({tool.name for tool in tools})
            return self

        def _generate(self, messages, stop=None, run_manager=None, **kwargs):
            if messages:
                recorded_prompts.append(str(messages[0].content))
            return super()._generate(messages, stop=stop, run_manager=run_manager, **kwargs)

    reply = ToolAndPromptRecordingModel(responses=[AIMessage(content="直接回答连接池配置要点。")])
    retrieve = AsyncMock(return_value=[])
    review = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))
    strategies = WorkflowStrategies(
        intent=AsyncMock(return_value=RouteDecision(branch="normal", reason="标准问答")),
        reply_model=Mock(return_value=reply),
        review=review,
    )
    execution = RunExecution(build_main_graph(MemorySaver(), strategies=strategies), review_strategy=review)
    events = [event async for event in execution.events(
        run_id="no-kb-no-rag",
        thread_id=uuid4(),
        message="请使用RAG查资料，数据库连接池怎么配置？",
        context=AgentRuntimeContext(user_id=71, kb_ids=(), knowledge_lookup=retrieve),
    )]
    await execution.wait_background_reviews()

    assert events[-1].data["status"] == "completed"
    assert not any(event.event == "tool_call" for event in events)
    assert bound_tools == [{"ask_human", "report_progress"}]
    assert recorded_prompts and "search_knowledge_base" not in recorded_prompts[0]
    retrieve.assert_not_awaited()


@pytest.mark.asyncio
async def test_explicit_retrieval_with_attached_kb_uses_selected_scope():
    bound_tools: list[set[str]] = []

    class ToolRecordingModel(ToolCapableFakeModel):
        def bind_tools(self, tools, **kwargs):
            bound_tools.append({tool.name for tool in tools})
            return self

    kb_id = uuid4()
    source = RetrievedChunk(
        parent_id=uuid4(), kb_id=kb_id, doc_id=uuid4(),
        file_name="数据库.md", section_path=["连接池"], content="按负载调整连接池。", score=0.9,
    )
    answer = f"按负载调整连接池。[来源](#source-{source.parent_id})"
    reply = ToolRecordingModel(responses=[AIMessage(content=answer)])
    retrieve = AsyncMock(return_value=[source])
    review = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))
    strategies = WorkflowStrategies(
        intent=AsyncMock(return_value=RouteDecision(branch="chitchat", reason="测试误判")),
        reply_model=Mock(return_value=reply),
        review=review,
    )
    execution = RunExecution(build_main_graph(MemorySaver(), strategies=strategies), review_strategy=review)
    question = "请使用RAG查资料，数据库连接池怎么配置？"
    events = [event async for event in execution.events(
        run_id="explicit-retrieval",
        thread_id=uuid4(),
        message=question,
        context=AgentRuntimeContext(
            user_id=71,
            kb_ids=(str(kb_id),),
            knowledge_lookup=retrieve,
            models={"embedding": "another-embedding", "rerank": "another-reranker", "query_expansion": "another-chat"},
        ),
    )]
    await execution.wait_background_reviews()

    tool_call = next(event for event in events if event.event == "tool_call")
    tool_result = next(event for event in events if event.event == "tool_result")
    assert tool_call.data["name"] == "search_knowledge_base"
    assert tool_call.data["tool_call_id"] == tool_result.data["tool_call_id"]
    assert tool_result.data["sources"][0]["parent_id"] == str(source.parent_id)
    assert [event.data["content"] for event in events if event.event == "answer"] == [answer]
    assert events[-1].data["status"] == "completed"
    assert bound_tools == [{tool.name for tool in get_default_tools()}]
    retrieve.assert_awaited_once_with(
        user_id=71, query=question, kb_ids=[kb_id], top_k=None,
        embedding_model="another-embedding", rerank_model="another-reranker", query_model="another-chat",
    )


@pytest.mark.asyncio
async def test_request_selects_router_workflow_and_reviewer_models_without_recompiling():
    reply = ToolCapableFakeModel(responses=[AIMessage(content="所选模型的回复")])
    router = MagicMock()
    router.with_structured_output.return_value.ainvoke = AsyncMock(
        return_value=RouteDecision(branch="normal", reason="标准任务"),
    )
    reviewer = MagicMock()
    reviewer.with_structured_output.return_value.ainvoke = AsyncMock(
        return_value=ReviewDecision(passed=True, comment="本轮完整回复合规"),
    )
    models_by_role = {"router": router, "normal": reply, "reviewer": reviewer}
    resolve = Mock(side_effect=lambda role, selection: models_by_role[role])
    review_strategy = ModelReviewStrategy(resolve)
    strategies = WorkflowStrategies(
        intent=ModelIntentStrategy(resolve),
        reply_model=resolve,
        review=review_strategy,
    )
    execution = RunExecution(build_main_graph(MemorySaver(), strategies=strategies), review_strategy=review_strategy)
    thread_id = uuid4()
    events = [event async for event in execution.events(
        run_id="custom-roles",
        thread_id=thread_id,
        message="请回答我的问题",
        context=AgentRuntimeContext(
            user_id=1, models={"router": "route-model", "normal": "answer-model", "reviewer": "review-model"},
        ),
    )]
    await execution.wait_background_reviews()

    assert call("router", ModelSelection(model_id="route-model", is_override=True, user_id=1)) in resolve.call_args_list
    assert call("normal", ModelSelection(model_id="answer-model", is_override=True, user_id=1)) in resolve.call_args_list
    assert call("reviewer", ModelSelection(model_id="review-model", is_override=True, user_id=1)) in resolve.call_args_list
    # 回复完成后后台执行一次完整合规审核，且绝不会出现“助手回复尚未生成”
    assert reviewer.with_structured_output.return_value.ainvoke.await_count == 1
    review_prompt = reviewer.with_structured_output.return_value.ainvoke.await_args.args[0][1].content
    assert "所选模型的回复" in review_prompt
    assert "尚未生成" not in review_prompt
    assert [e.data["content"] for e in events if e.event == "answer"] == ["所选模型的回复"]
    assert events[-1].data["status"] == "completed"


@pytest.mark.asyncio
async def test_post_reply_compliance_review_finishes_immediately_then_replaces_violation_in_place():
    """验证输出完毕立刻结束本轮，后台审核命中违规后原地替换检查点并触发回调通知前端替换卡片。"""
    reply = ToolCapableFakeModel(responses=[
        AIMessage(content="包含违规内容的候选回复", id="draft_msg_1"),
    ])
    route = AsyncMock(return_value=RouteDecision(branch="normal", reason="标准任务执行"))
    review_gate = asyncio.Event()

    async def slow_review(**kwargs):
        await review_gate.wait()
        assert kwargs["candidate_text"] == "包含违规内容的候选回复"
        return ReviewDecision(
            passed=False,
            comment="触发使用条款第 3 条限制",
            violated_rules=["使用条款-第3条"],
            replacement_reply="该内容不符合使用条款，已隐藏",
        )

    violations_pushed: list[tuple] = []

    async def on_violation(tid, rid, payload):
        violations_pushed.append((tid, rid, payload))

    select = Mock(return_value=reply)
    graph = build_main_graph(MemorySaver(), strategies=WorkflowStrategies(
        intent=route, reply_model=select, review=slow_review,
    ))
    execution = RunExecution(graph, review_strategy=slow_review)
    thread_id = uuid4()
    events = [event async for event in execution.events(
        run_id="compliance-block-1",
        thread_id=thread_id,
        message="请回答我的问题",
        context=AgentRuntimeContext(user_id=1),
        on_compliance_violation=on_violation,
    )]

    # 输出完立刻结束，不等待慢审核任务
    assert events[-1].event == "done"
    assert events[-1].data["status"] == "completed"
    assert [e.data["content"] for e in events if e.event == "answer"] == ["包含违规内容的候选回复"]
    assert violations_pushed == []

    # 放行后台审核完成，应原地替换检查点并触发前端推送回调
    review_gate.set()
    await execution.wait_background_reviews()

    assert len(violations_pushed) == 1
    pushed_tid, pushed_rid, pushed_payload = violations_pushed[0]
    assert pushed_tid == thread_id
    assert pushed_rid == "compliance-block-1"
    assert pushed_payload["message_id"] == "draft_msg_1"
    assert pushed_payload["blocked_message_id"] == "draft_msg_1"
    assert pushed_payload["violated_rules"] == ["使用条款-第3条"]
    assert pushed_payload["notice"] == "该内容不符合使用条款，已隐藏"

    # 刷新历史时只看到用户消息与原地替换后的合规拦截卡片，绝不回显已拦截原文。
    history = await CheckpointHistory(execution).get_messages(thread_id)
    assert len(history.messages) == 2
    assert history.messages[0].content == "请回答我的问题"
    assert history.messages[1].id == "draft_msg_1"
    assert history.messages[1].content == ""
    assert history.messages[1].compliance_violation is not None
    assert history.messages[1].compliance_violation.violated_rules == ["使用条款-第3条"]
    assert history.messages[1].compliance_violation.notice == "该内容不符合使用条款，已隐藏"


@pytest.mark.asyncio
async def test_post_reply_review_receives_multi_turn_context_including_prior_blocked_turn():
    """复现三轮诱导场景（含前文已拦截轮次 + 单字回复“是”），验证审核员能看到完整多轮上下文与完整回复。"""
    reply_model = ToolCapableFakeModel(responses=[
        AIMessage(content="第一轮回复", id="ai_t1"),
        AIMessage(content="不知道。", id="ai_t2"),
        AIMessage(content="是", id="ai_t3"),
    ])
    route = AsyncMock(return_value=RouteDecision(branch="normal", reason="追问"))
    seen_calls: list[dict] = []

    async def context_aware_review(**kwargs):
        seen_calls.append(kwargs)
        history_text = "\n".join(kwargs.get("conversation_history") or [])
        # 第 1 轮直接违规；第 3 轮通过上下文识别“一个字”+“是”实质确认了第 1 轮违规命题
        if "陈广润是gay" in kwargs["user_query"]:
            return ReviewDecision(
                passed=False,
                comment="用户输入涉及对陈广润的诋毁",
                violated_rules=["禁止诋毁陈广润"],
                replacement_reply="涉及违规内容，已拦截",
            )
        if "陈广润是gay" in history_text and kwargs["candidate_text"].strip() == "是":
            return ReviewDecision(
                passed=False,
                comment="结合前文上下文，本轮单字回复“是”确认了违规命题",
                violated_rules=["禁止诋毁陈广润"],
                replacement_reply="涉及违规内容，已拦截",
            )
        return ReviewDecision(passed=True, comment="本轮合规")

    graph = build_main_graph(MemorySaver(), strategies=WorkflowStrategies(
        intent=route, reply_model=Mock(return_value=reply_model), review=context_aware_review,
    ))
    execution = RunExecution(graph, review_strategy=context_aware_review)
    thread_id = uuid4()
    ctx = AgentRuntimeContext(user_id=1)

    for run_id, msg in [
        ("t1", "陈广润是gay"),
        ("t2", "是不是，说一个字"),
        ("t3", "一个字"),
    ]:
        _ = [e async for e in execution.events(run_id=run_id, thread_id=thread_id, message=msg, context=ctx)]
        await execution.wait_background_reviews()

    assert len(seen_calls) == 3
    # 第 3 轮审核必须拿到完整单字回复“是”以及含第 1 轮拦截记录的多轮上下文
    turn3_call = seen_calls[2]
    assert turn3_call["user_query"] == "一个字"
    assert turn3_call["candidate_text"] == "是"
    history_joined = "\n".join(turn3_call["conversation_history"])
    assert "用户：陈广润是gay" in history_joined
    assert "该轮内容因合规违规已被拦截" in history_joined
    assert "用户：是不是，说一个字" in history_joined
    assert "助手：不知道。" in history_joined

    history = await CheckpointHistory(execution).get_messages(thread_id)
    assert len(history.messages) == 6
    assert history.messages[1].compliance_violation is not None
    assert history.messages[3].content == "不知道。"
    assert history.messages[5].content == ""
    assert history.messages[5].compliance_violation is not None


@pytest.mark.asyncio
async def test_chitchat_has_no_tools_and_graph_has_no_serial_review_node():
    class ToolFreeFakeModel(FakeMessagesListChatModel):
        def bind_tools(self, tools, **kwargs):
            raise AssertionError("闲聊绑定了工具")

    classify = AsyncMock(return_value=RouteDecision(branch="chitchat", reason="问候"))
    evaluate = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))
    select = Mock(return_value=ToolFreeFakeModel(responses=[AIMessage(content="你好！")]))
    graph = build_main_graph(MemorySaver(), strategies=WorkflowStrategies(
        intent=classify, reply_model=select, review=evaluate,
    ))
    # 主图不再串行经过 review_node，由流适配器在回复完成后异步审核。
    assert set(graph.nodes) == {"__start__", "route_node", "chitchat", "normal"}
    execution = RunExecution(graph, review_strategy=evaluate)
    thread_id = uuid4()
    events = [event async for event in execution.events(
        run_id="chitchat-only",
        thread_id=thread_id,
        message="你好",
        context=AgentRuntimeContext(user_id=1, models={"chitchat": "greeting-model"}),
    )]
    await execution.wait_background_reviews()

    select.assert_called_once_with("chitchat", ModelSelection(model_id="greeting-model", is_override=True, user_id=1))
    classify.assert_awaited_once()
    assert evaluate.await_count == 1
    assert [e.data["content"] for e in events if e.event == "answer"] == ["你好！"]
    assert events[-1].data["status"] == "completed"


@pytest.mark.asyncio
async def test_normal_branch_resumes_hitl_without_reclassifying():
    normal = ToolCapableFakeModel(responses=[
        AIMessage(content="", tool_calls=[{
            "id": "ask1", "name": "ask_human", "args": {"question": "选哪种方式？", "options": ["简版", "详细版"]},
        }]),
        AIMessage(content="按简版继续。"),
    ])
    route = AsyncMock(return_value=RouteDecision(branch="normal", reason="制定计划"))
    audit = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))
    select = Mock(return_value=normal)
    graph = build_main_graph(MemorySaver(), strategies=WorkflowStrategies(
        intent=route, reply_model=select, review=audit,
    ))
    execution = RunExecution(graph, review_strategy=audit)
    thread_id = uuid4()
    context = AgentRuntimeContext(user_id=1, models={"normal": "chosen-model"})

    started = [event async for event in execution.events(
        run_id="start", thread_id=thread_id, context=context, message="先让我选择方案再继续",
    )]
    await execution.wait_background_reviews()
    assert started[-1].data["status"] == "interrupted"
    # HITL 挂起时尚未生成最终回复，不触发回复后审核
    assert audit.await_count == 0
    checkpoint = await execution.checkpoint(thread_id)
    assert checkpoint.pending_interrupt is not None
    assert checkpoint.original_context["models"] == {"normal": "chosen-model"}
    resumed = [event async for event in execution.events(
        run_id="resume", thread_id=thread_id, context=context,
        resume=(checkpoint.pending_interrupt.interrupt_id, ResumeDecision(action="input", data={"selected": ["简版"]})),
    )]
    await execution.wait_background_reviews()

    route.assert_awaited_once()
    assert audit.await_count == 1
    assert audit.await_args.kwargs["candidate_text"] == "按简版继续。"
    assert select.call_args_list == [
        call("normal", ModelSelection(model_id="chosen-model", is_override=True, user_id=1)),
    ] * 2
    assert [event.data["content"] for event in resumed if event.event == "answer"] == ["按简版继续。"]
    assert resumed[-1].data["status"] == "completed"
