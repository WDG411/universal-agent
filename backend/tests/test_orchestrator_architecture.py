# 用可控策略验证图路由、模型覆盖、检索、实时流式直出与并行合规拦截，不依赖真实模型。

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
        return_value=ReviewDecision(passed=True, comment="通过"),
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

    assert call("router", ModelSelection(model_id="route-model", is_override=True, user_id=1)) in resolve.call_args_list
    assert call("normal", ModelSelection(model_id="answer-model", is_override=True, user_id=1)) in resolve.call_args_list
    assert call("reviewer", ModelSelection(model_id="review-model", is_override=True, user_id=1)) in resolve.call_args_list
    # 请求发起时先并行预审用户输入，流结束时再对未审正文做收口核验。
    assert reviewer.with_structured_output.return_value.ainvoke.await_count == 2
    assert [e.data["content"] for e in events if e.event == "answer"] == ["所选模型的回复"]
    assert events[-1].data["status"] == "completed"


@pytest.mark.asyncio
async def test_parallel_compliance_review_emits_violation_signal_and_persists_card():
    reply = ToolCapableFakeModel(responses=[
        AIMessage(content="包含违规内容的候选回复", id="draft_msg_1"),
    ])
    route = AsyncMock(return_value=RouteDecision(branch="normal", reason="标准任务执行"))
    review = AsyncMock(return_value=ReviewDecision(
        passed=False,
        comment="触发使用条款第 3 条限制",
        violated_rules=["使用条款-第3条"],
        replacement_reply="该内容不符合使用条款，已隐藏",
    ))
    select = Mock(return_value=reply)
    graph = build_main_graph(MemorySaver(), strategies=WorkflowStrategies(
        intent=route, reply_model=select, review=review,
    ))
    execution = RunExecution(graph, review_strategy=review)
    thread_id = uuid4()
    events = [event async for event in execution.events(
        run_id="compliance-block-1",
        thread_id=thread_id,
        message="请回答我的问题",
        context=AgentRuntimeContext(user_id=1),
    )]

    # 输入预审即刻命中违规时无需再次调用审核收口。
    review.assert_awaited_once()

    violation_events = [e for e in events if e.event == "compliance_violation"]
    assert len(violation_events) == 1
    assert violation_events[0].data["violated_rules"] == ["使用条款-第3条"]
    assert violation_events[0].data["notice"] == "该内容不符合使用条款，已隐藏"
    assert "final_message_id" not in events[-1].data

    # 刷新历史时只看到用户消息与合规拦截卡片，绝不回显已拦截原文。
    history = await CheckpointHistory(execution).get_messages(thread_id)
    assert len(history.messages) == 2
    assert history.messages[0].content == "请回答我的问题"
    assert history.messages[1].content == ""
    assert history.messages[1].compliance_violation is not None
    assert history.messages[1].compliance_violation.violated_rules == ["使用条款-第3条"]
    assert history.messages[1].compliance_violation.notice == "该内容不符合使用条款，已隐藏"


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
    # 主图不再串行经过 review_node，由流适配器并行审核。
    assert set(graph.nodes) == {"__start__", "route_node", "chitchat", "normal"}
    execution = RunExecution(graph, review_strategy=evaluate)
    thread_id = uuid4()
    events = [event async for event in execution.events(
        run_id="chitchat-only",
        thread_id=thread_id,
        message="你好",
        context=AgentRuntimeContext(user_id=1, models={"chitchat": "greeting-model"}),
    )]

    select.assert_called_once_with("chitchat", ModelSelection(model_id="greeting-model", is_override=True, user_id=1))
    classify.assert_awaited_once()
    assert evaluate.await_count == 2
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
    assert started[-1].data["status"] == "interrupted"
    checkpoint = await execution.checkpoint(thread_id)
    assert checkpoint.pending_interrupt is not None
    assert checkpoint.original_context["models"] == {"normal": "chosen-model"}
    resumed = [event async for event in execution.events(
        run_id="resume", thread_id=thread_id, context=context,
        resume=(checkpoint.pending_interrupt.interrupt_id, ResumeDecision(action="input", data={"selected": ["简版"]})),
    )]

    route.assert_awaited_once()
    assert audit.await_count == 2
    assert select.call_args_list == [
        call("normal", ModelSelection(model_id="chosen-model", is_override=True, user_id=1)),
    ] * 2
    assert [event.data["content"] for event in resumed if event.event == "answer"] == ["按简版继续。"]
    assert resumed[-1].data["status"] == "completed"
