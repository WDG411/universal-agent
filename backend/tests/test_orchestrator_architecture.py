# 用可控聊天替身验证图路由、模型覆盖、显式检索和审核重试。无需访问真实模型提供商。

import asyncio  # 使用 Python 异步任务与事件循环。
import sys  # 读取操作系统标识及模块运行环境。
from unittest.mock import AsyncMock, MagicMock, patch  # 模拟协程并记录等待参数，并在测试范围内替换外部依赖。
from uuid import uuid4  # 生成独立的随机标识。

from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel  # 引入 FakeMessagesListChatModel，供下文使用。
from langchain_core.messages import AIMessage, HumanMessage  # 识别或构造模型消息，并识别或构造用户消息。
from langgraph.checkpoint.memory import MemorySaver  # 引入 MemorySaver，供下文使用。
import pytest  # 声明测试用例、断言辅助和 fixtures。

from app.modules.runs.engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from app.modules.runs.engine.graphs.orchestrator import build_main_graph  # 编译可恢复的主图。
from app.modules.runs.engine.graphs.workflows import build_chitchat_workflow  # 构建无工具的闲聊分支。
# 引入供本文件共用的 ResumeDecision、ReviewDecision、RouteDecision。
from app.modules.runs.engine.schemas import ResumeDecision, ReviewDecision, RouteDecision
from app.modules.runs.engine.state import AgentRuntimeContext  # 引入 AgentRuntimeContext，供下文使用。
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval  # 判断用户是否明确要求检索。
from app.modules.runs.engine.tools import get_default_tools  # 取得正常回复分支的工具集。


if sys.platform == "win32":  # 仅当条件成立时执行：sys的 platform等于「win32」。
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())  # 调用 set_event_loop_policy 处理当前值。


# 固定模型回复与工具调用，隔离提供商波动以观察图选择。
class ToolCapableFakeModel(FakeMessagesListChatModel):  # 固定模型回复与工具调用，隔离提供商波动以观察图选择。
    def bind_tools(self, tools, **kwargs):  # 向模型声明可调用的工具。
        return self  # 返回当前实例。


# 编图无需任何上游客户端。默认职责变更后，同一个图的下一次调用应读取新模型。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_compiled_workflow_resolves_default_model_on_every_call():  # 验证 compiled workflow resolves default model on every call 场景。
    first = ToolCapableFakeModel(responses=[AIMessage(content="第一模型")])  # 创建 ToolCapableFakeModel 实例，结果存入first。
    second = ToolCapableFakeModel(responses=[AIMessage(content="第二模型")])  # 创建 ToolCapableFakeModel 实例，结果存入second。
    with patch(  # 在受控上下文中patch 的结果，退出时自动清理。
        "app.modules.runs.engine.graphs.workflows.get_role_model", side_effect=[first, second],  # 为调用传入 side_effect。
    ) as resolve:  # 使用resolve作为当前表达式的输入。
        graph = build_chitchat_workflow()  # 构建无工具的闲聊分支，结果存入已编译主图。
        resolve.assert_not_called()  # 核对该依赖没有执行。

        for text in ("第一模型", "第二模型"):  # 逐项处理有序元组中的 text。
            result = await graph.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入result。
                {"messages": [HumanMessage(content="你好")]},  # 提供正文内容。
                context=AgentRuntimeContext(user_id=1),  # 提供账户 ID。
            )  # 结束 graph.ainvoke 的参数列表。
            assert result["messages"][-1].content == text  # 验证正文内容等于text。

    assert [call.args for call in resolve.call_args_list] == [("chitchat",), ("chitchat",)]  # 验证逐项生成的列表等于有序列表。


# 核对正常分支的工具清单，避免已移除的示例工具再次进入模型请求。
def test_default_tools_exclude_legacy_demo_tools():  # 验证默认工具集仅保留核心工具。
    assert {tool.name for tool in get_default_tools()} == {  # 精确匹配名称，任何意外添加或移除都导致测试失败。
        "ask_human",  # 向用户提问并挂起当前轮。
        "search_knowledge_base",  # 检索用户可访问的知识库。
        "report_progress",  # 发送可独立查看的执行进度。
    }  # 结束正常分支预期的完整工具集。


def test_rag_intent_distinguishes_attachment_scope_from_opt_out():  # 区分用户不挂载特定库与明确禁止检索的表达。
    assert explicitly_requests_retrieval("测试不挂载具体知识库时，是否会使用RAG，并提供引用")  # 验证判断用户是否明确要求检索满足本用例的预期。
    assert not explicitly_requests_retrieval("不使用 RAG，直接解释连接池")  # 验证反向条件，防止不应发生的行为。
    assert not explicitly_requests_retrieval("不用RAG，直接回答")  # 验证反向条件，防止不应发生的行为。
    assert not explicitly_requests_retrieval("解释什么是 RAG")  # 验证反向条件，防止不应发生的行为。


# 显式检索需求从当轮上下文调用用户范围内的检索。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_explicit_retrieval_with_no_attachment_uses_owned_scope():  # 验证 explicit retrieval with no attachment uses owned scope 场景。
    workflow_llm = ToolCapableFakeModel(responses=[  # 创建 ToolCapableFakeModel 实例，结果存入workflow_llm。
        AIMessage(content="", tool_calls=[{  # 提供正文内容。
            "id": "search1", "name": "search_knowledge_base", "args": {"query": "数据库连接池"},  # 将id加入当前映射。
        }]),  # 结束当前键值映射。
        AIMessage(content="未找到相关资料。"),  # 提供正文内容。
    ])  # 结束当前集合。
    tool_choices = []  # 设置tool_choices。
    bound_tools = []  # 设置bound_tools。

    def bind_tools(model, tools, **kwargs):  # 向模型声明可调用的工具。
        tool_choices.append(kwargs.get("tool_choice"))  # 把当前项追加到末尾。
        bound_tools.append({tool.name for tool in tools})  # 把当前项追加到末尾。
        return model  # 返回模型客户端。

    review = MagicMock()  # 创建 MagicMock 实例，结果存入review。
    review.ainvoke = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))  # 创建 AsyncMock 实例，结果存入review.ainvoke。
    reviewer_model = MagicMock()  # 创建 MagicMock 实例，结果存入reviewer_model。
    reviewer_model.with_structured_output.return_value = review  # 设置reviewer_model.with_structured_output.return_value。
    retrieve = AsyncMock(return_value=[])  # 创建 AsyncMock 实例，结果存入retrieve。
    # 即使误判为闲聊，显式检索仍必须进入正常分支供工具执行。
    route = AsyncMock(return_value=RouteDecision(branch="chitchat", reason="测试误判"))  # 创建 AsyncMock 实例，结果存入route。
    with (  # 在受控上下文中object 的结果，退出时自动清理。
        patch.object(ToolCapableFakeModel, "bind_tools", autospec=True, side_effect=bind_tools),  # 为调用传入 autospec。
        patch("app.modules.runs.engine.router.IntentRouter._classify_intent", new=route),  # 为调用传入 new。
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", return_value=workflow_llm),  # 为调用传入 return_value。
        patch("app.modules.runs.engine.reviewer.get_role_model", return_value=reviewer_model),  # 为调用传入 return_value。
    ):  # 上下文全部进入后执行下面的步骤。
        graph = build_main_graph(checkpointer=MemorySaver())  # 编译可恢复的主图，结果存入已编译主图。
        await graph.ainvoke(  # 等待异步运行组件并等待结构化结果完成。
            {"messages": [HumanMessage(content="请使用RAG查资料，数据库连接池怎么配置？")]},  # 提供正文内容。
            config={"configurable": {"thread_id": "explicit_retrieval"}},  # 提供执行配置。
            context=AgentRuntimeContext(  # 提供运行上下文。
                user_id=71,  # 提供账户 ID。
                knowledge_lookup=retrieve,  # 提供运行时注入的知识库查询能力。
                models={"embedding": "another-embedding", "rerank": "another-reranker", "query_expansion": "another-chat"},  # 为调用传入 models。
            ),  # 结束 AgentRuntimeContext 的参数列表。
        )  # 结束 graph.ainvoke 的参数列表。
    assert tool_choices == ["search_knowledge_base", None]  # 验证tool_choices等于有序列表。
    assert bound_tools == [{tool.name for tool in get_default_tools()}] * 2  # 验证bound_tools等于按运算规则计算的值。
    retrieve.assert_awaited_once_with(  # 核对仅一次异步调用且参数完整匹配。
        user_id=71, query="数据库连接池", kb_ids=None, top_k=None,  # 提供账户 ID。
        embedding_model="another-embedding", rerank_model="another-reranker", query_model="another-chat",  # 提供查询扩展模型。
    )  # 结束参数声明，进入函数体。


# 独立验证每个职责使用当轮模型覆盖，图实例无需重建。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 request selects router workflow and reviewer models without recompiling 场景。
async def test_request_selects_router_workflow_and_reviewer_models_without_recompiling():
    default_llm = ToolCapableFakeModel(responses=[AIMessage(content="默认回复")])  # 创建 ToolCapableFakeModel 实例，结果存入default_llm。
    selected_llm = ToolCapableFakeModel(responses=[AIMessage(content="所选模型的回复")])  # 创建 ToolCapableFakeModel 实例，结果存入selected_llm。
    router = MagicMock()  # 创建 MagicMock 实例，结果存入router。
    router.with_structured_output.return_value.ainvoke = AsyncMock(  # 创建 AsyncMock 实例，结果存入router.with_structured_output.return_value.ainvoke。
        return_value=RouteDecision(branch="normal", reason="标准任务"),  # 为调用传入 branch。
    )  # 结束 AsyncMock 的参数列表。
    reviewer = MagicMock()  # 创建 MagicMock 实例，结果存入reviewer。
    # 创建 AsyncMock 实例，结果存入reviewer.with_structured_output.return_value.ainvoke。
    reviewer.with_structured_output.return_value.ainvoke = AsyncMock(
        return_value=ReviewDecision(passed=True, comment="通过"),  # 为调用传入 passed。
    )  # 结束 AsyncMock 的参数列表。
    with (  # 在受控上下文中patch 的结果，退出时自动清理。
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", return_value=default_llm),  # 为调用传入 return_value。
        patch("app.modules.runs.engine.graphs.workflows.get_chat_model", return_value=selected_llm) as choose_chat,  # 为调用传入 return_value。
        patch("app.modules.runs.engine.router.get_chat_model", return_value=router) as choose_router,  # 为调用传入 return_value。
        patch("app.modules.runs.engine.reviewer.get_chat_model", return_value=reviewer) as choose_reviewer,  # 为调用传入 return_value。
    ):  # 上下文全部进入后执行下面的步骤。
        graph = build_main_graph(checkpointer=MemorySaver())  # 编译可恢复的主图，结果存入已编译主图。
        result = await graph.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入result。
            {"messages": [HumanMessage(content="请回答我的问题")]},  # 提供正文内容。
            config={"configurable": {"thread_id": "custom_roles"}},  # 提供执行配置。
            context=AgentRuntimeContext(  # 提供运行上下文。
                user_id=1,  # 提供账户 ID。
                models={"router": "route-model", "normal": "answer-model", "reviewer": "review-model"},  # 为调用传入 models。
            ),  # 结束 AgentRuntimeContext 的参数列表。
        )  # 结束 graph.ainvoke 的参数列表。

    choose_router.assert_called_once_with("route-model", with_fallback=False)  # 核对仅一次调用且参数完整匹配。
    choose_chat.assert_called_once_with("answer-model", with_fallback=False)  # 核对仅一次调用且参数完整匹配。
    choose_reviewer.assert_called_once_with("review-model", with_fallback=False)  # 核对仅一次调用且参数完整匹配。
    assert result["messages"][-1].content == "所选模型的回复"  # 验证正文内容等于「所选模型的回复」。


# 自动入口由分类选择工作流，审核最多触发受限的重新生成。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_default_mode_routes_via_llm_and_reviews_with_single_retry():  # 验证 default mode routes via llm and reviews with single retry 场景。
    """正常分支回复未通过审核时，返回同一分支修订一次。"""
    workflow_llm = ToolCapableFakeModel(  # 创建 ToolCapableFakeModel 实例，结果存入workflow_llm。
        responses=[  # 为调用传入 responses。
            AIMessage(content="初版漏答草稿", id="draft_msg_1"),  # 为调用传入 id。
            AIMessage(content="修订后的完整准确答案", id="final_msg_1"),  # 为调用传入 id。
        ]  # 结束当前集合。
    )  # 结束 ToolCapableFakeModel 的参数列表。

    router_structured = MagicMock()  # 创建 MagicMock 实例，结果存入router_structured。
    router_structured.ainvoke = AsyncMock(  # 创建 AsyncMock 实例，结果存入router_structured.ainvoke。
        return_value=RouteDecision(branch="normal", reason="标准任务执行")  # 为调用传入 branch。
    )  # 结束 AsyncMock 的参数列表。

    reviewer_structured = MagicMock()  # 创建 MagicMock 实例，结果存入reviewer_structured。
    reviewer_structured.ainvoke = AsyncMock(  # 创建 AsyncMock 实例，结果存入reviewer_structured.ainvoke。
        side_effect=[  # 为调用传入 side_effect。
            ReviewDecision(  # 使用ReviewDecision作为当前表达式的输入。
                passed=False,  # 为调用传入 passed。
                comment="漏答了关键条件",  # 为调用传入 comment。
                revision_instruction="请补充完整答案",  # 为调用传入 revision_instruction。
            ),  # 结束 ReviewDecision 的参数列表。
            ReviewDecision(passed=True, comment="回答完整准确"),  # 为调用传入 passed。
        ]  # 结束当前集合。
    )  # 结束 AsyncMock 的参数列表。

    def fake_get_role_model(role: str, **kwargs):  # 声明 fake_get_role_model 入口，具体输入和返回值由签名约束。
        if role == "normal":  # 仅当条件成立时执行：模型职责等于「normal」。
            return workflow_llm  # 返回workflow_llm。
        if role in {"router", "reviewer"}:  # 仅当条件成立时执行：模型职责属于去重集合。
            mock_llm = MagicMock()  # 创建 MagicMock 实例，结果存入mock_llm。
            mock_llm.with_structured_output.return_value = (  # 按当前条件为mock_llm.with_structured_output.return_value选择对应值。
                router_structured if role == "router" else reviewer_structured  # 使用模型职责作为当前表达式的输入。
            )  # 结束参数声明，进入函数体。
            return mock_llm  # 返回mock_llm。
        raise AssertionError(f"unexpected role: {role}")  # 抛出创建 AssertionError 实例，交由上层处理。

    with (  # 在受控上下文中patch 的结果，退出时自动清理。
        patch("app.modules.runs.engine.graphs.workflows.get_role_model", side_effect=fake_get_role_model),  # 为调用传入 side_effect。
        patch("app.modules.runs.engine.router.get_role_model", side_effect=fake_get_role_model),  # 为调用传入 side_effect。
        patch("app.modules.runs.engine.reviewer.get_role_model", side_effect=fake_get_role_model),  # 为调用传入 side_effect。
    ):  # 上下文全部进入后执行下面的步骤。
        graph = build_main_graph(checkpointer=MemorySaver())  # 编译可恢复的主图，结果存入已编译主图。
        result = await graph.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入result。
            {"messages": [HumanMessage(content="请回答我的问题", id="user_msg_1")]},  # 为调用传入 id。
            config={"configurable": {"thread_id": "main_graph_auto_1"}},  # 提供执行配置。
            context=AgentRuntimeContext(user_id=1),  # 提供账户 ID。
        )  # 结束 graph.ainvoke 的参数列表。

    router_structured.ainvoke.assert_awaited_once()  # 核对协程恰好被等待一次。
    # 首次候选被 ReviewNode 拦截打回，重答后已达 MAX_REVIEW_REVISIONS 上限直接清理放行（避免多余二次审核耗时）
    reviewer_structured.ainvoke.assert_awaited_once()  # 核对协程恰好被等待一次。
    assert result["response_branch"] == "normal"  # 验证result中指定的项等于「normal」。
    assert result["revision_count"] == 1  # 验证result中指定的项等于1。
    assert result["review_passed"] is True  # 验证result中指定的项指向真。
    assert [m.content for m in result["messages"]] == ["请回答我的问题", "修订后的完整准确答案"]  # 验证逐项生成的列表等于有序列表。


# 闲聊使用自己的模型，无工具绑定，候选答案仍进入审核。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_chitchat_has_no_tools_and_still_passes_review():  # 验证 chitchat has no tools and still passes review 场景。
    chitchat = ToolCapableFakeModel(responses=[AIMessage(content="你好！")])  # 创建 ToolCapableFakeModel 实例，结果存入chitchat。
    router = MagicMock()  # 创建 MagicMock 实例，结果存入router。
    classify = AsyncMock(return_value=RouteDecision(branch="chitchat", reason="问候"))  # 创建 AsyncMock 实例，结果存入classify。
    router.with_structured_output.return_value.ainvoke = classify  # 设置router.with_structured_output.return_value.ainvoke。
    reviewer = MagicMock()  # 创建 MagicMock 实例，结果存入reviewer。
    evaluate = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))  # 创建 AsyncMock 实例，结果存入evaluate。
    reviewer.with_structured_output.return_value.ainvoke = evaluate  # 设置reviewer.with_structured_output.return_value.ainvoke。

    with (  # 在受控上下文中patch 的结果，退出时自动清理。
        patch("app.modules.runs.engine.router.get_role_model", return_value=router),  # 为调用传入 return_value。
        patch("app.modules.runs.engine.graphs.workflows.get_chat_model", return_value=chitchat) as select,  # 为调用传入 return_value。
        patch("app.modules.runs.engine.reviewer.get_role_model", return_value=reviewer),  # 为调用传入 return_value。
        patch.object(ToolCapableFakeModel, "bind_tools", side_effect=AssertionError("闲聊绑定了工具")),  # 为调用传入 side_effect。
    ):  # 上下文全部进入后执行下面的步骤。
        graph = build_main_graph(checkpointer=MemorySaver())  # 编译可恢复的主图，结果存入已编译主图。
        assert set(graph.nodes) == {"__start__", "route_node", "chitchat", "normal", "review_node"}  # 验证设置标志或创建去重集合等于去重集合。
        result = await graph.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入result。
            {"messages": [HumanMessage(content="你好")]},  # 提供正文内容。
            config={"configurable": {"thread_id": "chitchat_only"}},  # 提供执行配置。
            context=AgentRuntimeContext(user_id=1, models={"chitchat": "greeting-model"}),  # 提供账户 ID。
        )  # 结束 graph.ainvoke 的参数列表。

    select.assert_called_once_with("greeting-model", with_fallback=False)  # 核对仅一次调用且参数完整匹配。
    classify.assert_awaited_once()  # 核对协程恰好被等待一次。
    evaluate.assert_awaited_once()  # 核对协程恰好被等待一次。
    assert result["response_branch"] == "chitchat"  # 验证result中指定的项等于「chitchat」。
    assert result["review_passed"] is True  # 验证result中指定的项指向真。
    assert result["messages"][-1].content == "你好！"  # 验证正文内容等于「你好！」。


# 使用正式主图验证正常分支暂停后能用同一检查点恢复，且不会重跑意图或改用闲聊模型。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_normal_branch_resumes_hitl_without_reclassifying():  # 验证 normal branch resumes hitl without reclassifying 场景。
    normal = ToolCapableFakeModel(responses=[  # 创建 ToolCapableFakeModel 实例，结果存入normal。
        AIMessage(content="", tool_calls=[{  # 提供正文内容。
            "id": "ask1", "name": "ask_human", "args": {"question": "选哪种方式？", "options": ["简版", "详细版"]},  # 将id加入当前映射。
        }]),  # 结束当前键值映射。
        AIMessage(content="按简版继续。"),  # 提供正文内容。
    ])  # 结束当前集合。
    route = AsyncMock(return_value=RouteDecision(branch="normal", reason="制定计划"))  # 创建 AsyncMock 实例，结果存入route。
    reviewer = MagicMock()  # 创建 MagicMock 实例，结果存入reviewer。
    audit = AsyncMock(return_value=ReviewDecision(passed=True, comment="通过"))  # 创建 AsyncMock 实例，结果存入audit。
    reviewer.with_structured_output.return_value.ainvoke = audit  # 设置reviewer.with_structured_output.return_value.ainvoke。
    execution = RunExecution(build_main_graph(MemorySaver()))  # 包装主图执行和流式翻译能力，结果存入execution。
    thread_id = uuid4()  # 生成独立的随机标识，结果存入会话 ID。
    context = AgentRuntimeContext(user_id=1, models={"normal": "chosen-model"})  # 创建 AgentRuntimeContext 实例，结果存入运行上下文。

    with (  # 在受控上下文中patch 的结果，退出时自动清理。
        patch("app.modules.runs.engine.router.IntentRouter._classify_intent", new=route),  # 为调用传入 new。
        patch("app.modules.runs.engine.graphs.workflows.get_chat_model", return_value=normal) as select,  # 为调用传入 return_value。
        patch("app.modules.runs.engine.reviewer.get_role_model", return_value=reviewer),  # 为调用传入 return_value。
    ):  # 上下文全部进入后执行下面的步骤。
        started = [event async for event in execution.events(  # 设置started。
            run_id="start", thread_id=thread_id, context=context, message="先让我选择方案再继续",  # 提供执行尝试 ID。
        )]  # 结束 execution.events 的参数列表。
        assert started[-1].data["status"] == "interrupted"  # 验证started中指定的项的 data中指定的项等于「interrupted」。
        checkpoint = await execution.checkpoint(thread_id)  # 等待checkpoint 的结果，结果存入checkpoint。
        assert checkpoint.pending_interrupt is not None  # 验证checkpoint的 pending_interrupt不指向空值。
        assert checkpoint.original_context["models"] == {"normal": "chosen-model"}  # 验证原轮次的配置快照中指定的项等于键值映射。
        resumed = [event async for event in execution.events(  # 设置resumed。
            run_id="resume", thread_id=thread_id, context=context,  # 提供执行尝试 ID。
            resume=(checkpoint.pending_interrupt.interrupt_id, ResumeDecision(action="input", data={"selected": ["简版"]})),  # 为调用传入 action。
        )]  # 结束 execution.events 的参数列表。

    route.assert_awaited_once()  # 核对协程恰好被等待一次。
    audit.assert_awaited_once()  # 核对协程恰好被等待一次。
    assert [call.args for call in select.call_args_list] == [("chosen-model",), ("chosen-model",)]  # 验证逐项生成的列表等于有序列表。
    assert [event.data["content"] for event in resumed if event.event == "answer"] == ["按简版继续。"]  # 验证逐项生成的列表等于有序列表。
    assert resumed[-1].data["status"] == "completed"  # 验证resumed中指定的项的 data中指定的项等于「completed」。
