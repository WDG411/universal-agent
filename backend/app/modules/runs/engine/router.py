# 根据当前请求、上一轮上下文和挂载情况选择工作流。兼容客户端可通过入口 ID 明确指定子图。

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, SystemMessage
from langgraph.runtime import Runtime
from langgraph.types import Command

from app.modules.runs.engine.prompts import ROUTER_SYSTEM_PROMPT
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval
from app.modules.runs.engine.schemas import RouteDecision, WorkflowId
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState
from app.core.logging import get_logger
from app.infra.llm import get_chat_model, get_role_model

logger = get_logger(__name__)

DIRECT_SELECTABLE_WORKFLOWS: tuple[WorkflowId, ...] = ("task_agent", "knowledge_agent")
ALL_WORKFLOWS: tuple[WorkflowId, ...] = (
    "task_agent",
    "knowledge_agent",
    "chitchat",
    "fallback",
)


# 从后向前取真实用户输入，忽略审核节点补入的内部消息。
def find_latest_user_query(messages: list[BaseMessage]) -> str:
    """逆序提取最近一条真实用户输入（跳过内部审核修正消息）"""
    for msg in reversed(messages):
        if isinstance(msg, HumanMessage) and not is_internal_message(msg):
            return extract_message_text(msg.content)
    return ""


# 只给路由模型提供有限的上一轮回答摘要，控制路由提示词长度。
def find_previous_assistant_reply(messages: list[BaseMessage]) -> str:
    """提取上一轮助手最终回复摘要，辅助路由层理解多轮上下文"""
    for msg in reversed(messages[:-1]):
        if isinstance(msg, AIMessage) and not msg.tool_calls:
            text = extract_message_text(msg.content).strip()
            if text:
                return text[:300]
    return ""


class IntentRouter:
    """第一层 RouteNode 策略组件：支持用户显式指定直达与默认意图识别分发"""

    # 同时设置目标节点和本轮审核初始状态，避免复用上一轮修订计数。
    @staticmethod
    def _build_command(
        target: WorkflowId,
        previous_workflow: str,
        reason: str,
    ) -> Command[WorkflowId]:
        return Command(
            update={
                "previous_workflow": previous_workflow,
                "active_workflow": target,
                "route_reason": reason,
                "revision_count": 0,
                "review_passed": False,
                "review_comment": "",
                "review_feedback_msg_id": "",
            },
            goto=target,
        )

    # 结构化分类返回目标和原因。调用失败时选择通用任务分支保留问答能力。
    @staticmethod
    async def _classify_intent(
        user_query: str,
        previous_workflow: str,
        previous_reply: str,
        kb_count: int = 0,
        model_name: str | None = None,
    ) -> tuple[WorkflowId, str]:
        """调用 router 角色模型执行结构化意图识别，异常时平滑降级至 task_agent"""
        try:
            chat_model = (
                get_chat_model(model_name, with_fallback=False)
                if model_name else get_role_model("router", disable_streaming=True)
            )
            model = chat_model.with_structured_output(RouteDecision)
            prompt = (
                f"上一轮工作流：{previous_workflow or '无'}\n"
                f"上一轮助手回复摘要：{previous_reply or '无'}\n"
                f"当前会话挂载知识库数量：{kb_count}\n"
                f"本轮用户输入：{user_query}"
            )
            decision = await model.ainvoke(
                [
                    SystemMessage(content=ROUTER_SYSTEM_PROMPT),
                    HumanMessage(content=prompt),
                ],
                config={"tags": ["nostream"]},
            )
            if isinstance(decision, RouteDecision) and decision.workflow in ALL_WORKFLOWS:
                return decision.workflow, decision.reason
        except Exception:  # noqa: BLE001
            logger.warning("RouteNode 意图识别异常，回退至 task_agent", exc_info=True)

        return "task_agent", "默认通用任务工作流"

    # 依次处理显式入口、显式检索和模型路由，再将选择落实为图跳转。
    async def __call__(
        self,
        state: AgentState,
        runtime: Runtime[AgentRuntimeContext],
    ) -> Command[WorkflowId]:
        messages = state.get("messages") or []
        previous_workflow = state.get("active_workflow") or ""
        requested_agent = runtime.context.agent_id if runtime.context else "default"

        if requested_agent in DIRECT_SELECTABLE_WORKFLOWS:
            target_direct: WorkflowId = requested_agent  # type: ignore[assignment]
            logger.info(
                "RouteNode 按用户指定入口直达子工作流",
                target_workflow=target_direct,
                previous_workflow=previous_workflow or None,
            )
            return self._build_command(
                target=target_direct,
                previous_workflow=previous_workflow,
                reason=f"用户显式指定工作流: {target_direct}",
            )

        user_query = find_latest_user_query(messages)
        if explicitly_requests_retrieval(user_query):
            return self._build_command("task_agent", previous_workflow, "用户明确要求检索知识库")

        kb_count = len(runtime.context.kb_ids) if runtime.context else 0
        target, reason = await self._classify_intent(
            user_query=user_query,
            previous_workflow=previous_workflow,
            previous_reply=find_previous_assistant_reply(messages),
            kb_count=kb_count,
            model_name=runtime.context.models.get("router") if runtime.context else None,
        )
        logger.info(
            "RouteNode 意图识别完成",
            target_workflow=target,
            previous_workflow=previous_workflow or None,
            reason=reason,
        )
        return self._build_command(target=target, previous_workflow=previous_workflow, reason=reason)
