# 用可控聊天替身验证图路由、模型覆盖、显式检索和审核重试。无需访问真实模型提供商。

import asyncio
import sys
from unittest.mock import AsyncMock, MagicMock, patch

from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langchain_core.messages import AIMessage, HumanMessage
from langgraph.checkpoint.memory import MemorySaver
import pytest

from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.modules.runs.engine.registry import init_agent_registry
from app.modules.runs.engine.schemas import ReviewDecision, RouteDecision
from app.modules.runs.engine.state import AgentRuntimeContext
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval


if sys.platform == "win32":
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())


# 固定模型回复与工具调用，隔离提供商波动以观察图选择。
class ToolCapableFakeModel(FakeMessagesListChatModel):
    def bind_tools(self, tools, **kwargs):
        return self


# 区分用户不挂载特定库与明确禁止检索的表达。
def test_rag_intent_distinguishes_attachment_scope_from_opt_out():
    assert explicitly_requests_retrieval("测试不挂载具体知识库时，是否会使用RAG，并提供引用")
    assert not explicitly_requests_retrieval("不使用 RAG，直接解释连接池")
    assert not explicitly_requests_retrieval("不用RAG，直接回答")
    assert not explicitly_requests_retrieval("解释什么是 RAG")


# 显式检索需求从当轮上下文调用用户范围内的检索。
@pytest.mark.asyncio
async def test_explicit_retrieval_with_no_attachment_uses_owned_scope():
    workflow_llm = ToolCapableFakeModel(responses=[
        AIMessage(content="", tool_calls=[{
            "id": "search1", "name": "search_knowledge_base", "args": {"query": "数据库连接池"},
        }]),
        AIMessage(content="未找到相关资料。"),
    ])
    tool_choices = []

    def bind_tools(model, tools, **kwargs):
        tool_choices.append(kwargs.get("tool_choice"))
        return model

    review = MagicMock()
    review.ainvoke = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))
    reviewer_model = MagicMock()
    reviewer_model.with_structured_output.return_value = review
    retrieve = AsyncMock(return_value=[])
    with (
        patch.object(ToolCapableFakeModel, "bind_tools", autospec=True, side_effect=bind_tools),
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", return_value=workflow_llm),
        patch("app.modules.runs.engine.reviewer.get_role_model", return_value=reviewer_model),
    ):
        graph = build_main_graph(checkpointer=MemorySaver())
        await graph.ainvoke(
            {"messages": [HumanMessage(content="请使用RAG查资料，数据库连接池怎么配置？")]},
            config={"configurable": {"thread_id": "explicit_retrieval"}},
            context=AgentRuntimeContext(
                user_id=71, agent_id="default",
                knowledge_lookup=retrieve,
                models={"embedding": "another-embedding", "rerank": "another-reranker", "query_expansion": "another-chat"},
            ),
        )
    assert tool_choices == ["search_knowledge_base", None]
    retrieve.assert_awaited_once_with(
        user_id=71, query="数据库连接池", kb_ids=None, top_k=None,
        embedding_model="another-embedding", rerank_model="another-reranker", query_model="another-chat",
    )


# 独立验证每个职责使用当轮模型覆盖，图实例无需重建。
@pytest.mark.asyncio
async def test_request_selects_router_workflow_and_reviewer_models_without_recompiling():
    default_llm = ToolCapableFakeModel(responses=[AIMessage(content="默认回复")])
    selected_llm = ToolCapableFakeModel(responses=[AIMessage(content="所选模型的回复")])
    router = MagicMock()
    router.with_structured_output.return_value.ainvoke = AsyncMock(
        return_value=RouteDecision(workflow="task_agent", reason="标准任务"),
    )
    reviewer = MagicMock()
    reviewer.with_structured_output.return_value.ainvoke = AsyncMock(
        return_value=ReviewDecision(passed=True, comment="通过"),
    )
    with (
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", return_value=default_llm),
        patch("app.modules.runs.engine.graphs.workflows.get_chat_model", return_value=selected_llm) as choose_chat,
        patch("app.modules.runs.engine.router.get_chat_model", return_value=router) as choose_router,
        patch("app.modules.runs.engine.reviewer.get_chat_model", return_value=reviewer) as choose_reviewer,
    ):
        graph = build_main_graph(checkpointer=MemorySaver())
        result = await graph.ainvoke(
            {"messages": [HumanMessage(content="请回答我的问题")]},
            config={"configurable": {"thread_id": "custom_roles"}},
            context=AgentRuntimeContext(
                user_id=1, agent_id="default",
                models={"router": "route-model", "default_chat": "answer-model", "reviewer": "review-model"},
            ),
        )

    choose_router.assert_called_once_with("route-model", with_fallback=False)
    choose_chat.assert_called_once_with("answer-model", with_fallback=False)
    choose_reviewer.assert_called_once_with("review-model", with_fallback=False)
    assert result["messages"][-1].content == "所选模型的回复"


# 自动入口由分类选择工作流，审核最多触发受限的重新生成。
@pytest.mark.asyncio
async def test_default_mode_routes_via_llm_and_reviews_with_single_retry():
    """验证默认通用助手模式：RouteNode(LLM意图识别) -> 子工作流 -> ReviewNode(打回重答1次) -> 输出"""
    workflow_llm = ToolCapableFakeModel(
        responses=[
            AIMessage(content="初版漏答草稿", id="draft_msg_1"),
            AIMessage(content="修订后的完整准确答案", id="final_msg_1"),
        ]
    )

    router_structured = MagicMock()
    router_structured.ainvoke = AsyncMock(
        return_value=RouteDecision(workflow="task_agent", reason="标准任务执行")
    )

    reviewer_structured = MagicMock()
    reviewer_structured.ainvoke = AsyncMock(
        side_effect=[
            ReviewDecision(
                passed=False,
                comment="漏答了关键条件",
                revision_instruction="请补充完整答案",
            ),
            ReviewDecision(passed=True, comment="回答完整准确"),
        ]
    )

    def fake_get_role_model(role: str, **kwargs):
        if role == "default_chat":
            return workflow_llm
        if role == "router":
            mock_llm = MagicMock()
            mock_llm.with_structured_output.side_effect = (
                lambda schema: router_structured if schema is RouteDecision else reviewer_structured
            )
            return mock_llm
        raise AssertionError(f"unexpected role: {role}")

    with (
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", side_effect=fake_get_role_model),
        patch("app.modules.runs.engine.router.get_role_model", side_effect=fake_get_role_model),
        patch("app.modules.runs.engine.reviewer.get_role_model", side_effect=fake_get_role_model),
    ):
        graph = build_main_graph(checkpointer=MemorySaver())
        result = await graph.ainvoke(
            {"messages": [HumanMessage(content="请回答我的问题", id="user_msg_1")]},
            config={"configurable": {"thread_id": "main_graph_auto_1"}},
            context=AgentRuntimeContext(user_id=1, agent_id="default"),
        )

    router_structured.ainvoke.assert_awaited_once()
    # 首次候选被 ReviewNode 拦截打回，重答后已达 MAX_REVIEW_REVISIONS 上限直接清理放行（避免多余二次审核耗时）
    reviewer_structured.ainvoke.assert_awaited_once()
    assert result["active_workflow"] == "task_agent"
    assert result["revision_count"] == 1
    assert result["review_passed"] is True
    assert [m.content for m in result["messages"]] == ["请回答我的问题", "修订后的完整准确答案"]


# 兼容的直达入口跳过识别，但最终回答仍接受审核节点。
@pytest.mark.asyncio
async def test_direct_workflow_skips_intent_llm_but_still_passes_review_node():
    """验证手动指定具体 Agent 模式：跳过路由 LLM 直达目标子工作流，且依然必须经过 ReviewNode 审核把关"""
    workflow_llm = ToolCapableFakeModel(
        responses=[AIMessage(content="知识库工作流回复", id="kb_msg_1")]
    )

    router_structured = MagicMock()
    router_structured.ainvoke = AsyncMock()

    reviewer_structured = MagicMock()
    reviewer_structured.ainvoke = AsyncMock(
        return_value=ReviewDecision(passed=True, comment="依据准确，审核通过")
    )

    def fake_get_role_model(role: str, **kwargs):
        if role == "default_chat":
            return workflow_llm
        if role == "router":
            mock_llm = MagicMock()
            mock_llm.with_structured_output.side_effect = (
                lambda schema: router_structured if schema is RouteDecision else reviewer_structured
            )
            return mock_llm
        raise AssertionError(f"unexpected role: {role}")

    with (
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", side_effect=fake_get_role_model),
        patch("app.modules.runs.engine.router.get_role_model", side_effect=fake_get_role_model),
        patch("app.modules.runs.engine.reviewer.get_role_model", side_effect=fake_get_role_model),
    ):
        registry = init_agent_registry(checkpointer=MemorySaver())
        kb_spec = registry.get("knowledge_agent")
        assert kb_spec is not None
        assert registry.get("hitl_assistant") is None

        result = await kb_spec.graph.ainvoke(
            {"messages": [HumanMessage(content="查询条款", id="u_direct_kb_1")]},
            config={"configurable": {"thread_id": "main_graph_direct_1"}},
            context=AgentRuntimeContext(user_id=1, agent_id="knowledge_agent"),
        )

    # 跳过意图识别 LLM，但依然严格执行了 ReviewNode 审核模型
    router_structured.ainvoke.assert_not_awaited()
    reviewer_structured.ainvoke.assert_awaited_once()
    assert result["active_workflow"] == "knowledge_agent"
    assert result["review_passed"] is True
    assert result["review_comment"] == "依据准确，审核通过"
    assert [m.content for m in result["messages"]] == ["查询条款", "知识库工作流回复"]
