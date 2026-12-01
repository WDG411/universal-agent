# 对工作流输出进行审核。若需要修订，用内部消息指导重试，并清理草稿和审核提示。

from uuid import uuid4

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, RemoveMessage, SystemMessage, ToolMessage
from langgraph.constants import END
from langgraph.runtime import Runtime
from langgraph.types import Command

from app.modules.runs.engine.prompts import REVIEWER_SYSTEM_PROMPT
from app.modules.runs.engine.router import ALL_WORKFLOWS, find_latest_user_query
from app.modules.runs.engine.schemas import ReviewDecision, WorkflowId
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState
from app.modules.runs.engine.turn_timing import complete_turn_message
from app.core.logging import get_logger
from app.infra.llm import get_chat_model, get_role_model
from app.infra.llm.roles import structured_chat_role

logger = get_logger(__name__)


# 从本轮末尾寻找可审核的助手回复，用户消息划定本轮边界。
def _find_latest_assistant_reply(messages: list[BaseMessage]) -> AIMessage | None:
    """逆序提取本轮子工作流产出的最终回复消息"""
    for msg in reversed(messages):
        if isinstance(msg, HumanMessage) and not is_internal_message(msg):
            break
        if isinstance(msg, AIMessage) and not msg.tool_calls:
            return msg
    return None


class OutputReviewer:
    """第三层 ReviewNode 质量把关组件：对所有子工作流输出统一审核，支持单次撤回打回重答"""

    def __init__(self, *, max_revisions: int = 1) -> None:
        self.max_revisions = max_revisions

    # 提交通过状态与耗时，审核产生的内部消息在结束时清理。
    @staticmethod
    def _approve_command(messages: list[BaseMessage], feedback_msg_id: str, comment: str = "") -> Command[str]:
        cleanup: list[BaseMessage] = [RemoveMessage(id=feedback_msg_id)] if feedback_msg_id else []
        completed_turn = complete_turn_message(messages)
        if completed_turn is not None:
            cleanup.append(completed_turn)
        update: dict[str, object] = {
            "messages": cleanup,
            "review_passed": True,
            "review_feedback_msg_id": "",
        }
        if comment:
            update["review_comment"] = comment
        return Command(update=update, goto=END)

    # 撤回已发布草稿，为原工作流补充内部反馈，并以次数上限防止反复审核。
    @staticmethod
    def _retry_command(
        *,
        active_workflow: str,
        revision_count: int,
        candidate_msg: AIMessage | None,
        previous_feedback_id: str,
        comment: str,
        instruction: str,
    ) -> Command[WorkflowId]:
        new_fb_id = f"internal_review_{uuid4().hex[:12]}"
        patch_messages: list[BaseMessage] = []
        if candidate_msg and candidate_msg.id:
            patch_messages.append(RemoveMessage(id=candidate_msg.id))
        if previous_feedback_id:
            patch_messages.append(RemoveMessage(id=previous_feedback_id))

        patch_messages.append(
            HumanMessage(
                id=new_fb_id,
                content=(
                    f"[系统审核修正要求] 你上一版草稿未通过质量审核，原因：{instruction}\n"
                    "请直接面向用户重新输出一份完整、准确的最终回答，不要提及审核过程。"
                ),
                additional_kwargs={"internal": True},
            )
        )

        retry_target: WorkflowId = (
            active_workflow if active_workflow in ALL_WORKFLOWS else "task_agent"
        )  # type: ignore[assignment]
        logger.warning(
            "ReviewNode 审核未通过，打回子工作流重答",
            target_workflow=retry_target,
            next_revision=revision_count + 1,
            comment=comment,
            instruction=instruction,
        )
        return Command(
            update={
                "messages": patch_messages,
                "revision_count": revision_count + 1,
                "review_passed": False,
                "review_comment": comment,
                "review_feedback_msg_id": new_fb_id,
            },
            goto=retry_target,
        )

    # 使用当前轮次指定的审核模型或默认角色。结构化输出统一转换为审核决定。
    @staticmethod
    async def _evaluate_reply(
        user_query: str,
        active_workflow: str,
        candidate_text: str,
        tool_context: list[str],
        model_name: str | None = None,
    ) -> ReviewDecision:
        """调用审核模型评估候选回答质量，异常时降级放行"""
        try:
            chat_model = (
                get_chat_model(model_name, with_fallback=False)
                if model_name else get_role_model(structured_chat_role("reviewer"), disable_streaming=True)
            )
            model = chat_model.with_structured_output(ReviewDecision)
            audit_prompt = (
                f"【用户问题】\n{user_query}\n\n"
                f"【子工作流 ({active_workflow}) 候选回复】\n{candidate_text}"
            )
            if tool_context:
                audit_prompt += "\n\n【本轮工具证据与用户补充】\n" + "\n\n".join(tool_context)
            verdict = await model.ainvoke(
                [
                    SystemMessage(content=REVIEWER_SYSTEM_PROMPT),
                    HumanMessage(content=audit_prompt),
                ],
                config={"tags": ["nostream"]},
            )
            if isinstance(verdict, ReviewDecision):
                return verdict
        except Exception:  # noqa: BLE001
            logger.warning("ReviewNode 调用异常，默认放行候选回复", active_workflow=active_workflow, exc_info=True)

        return ReviewDecision(passed=True, comment="回复完整切题")

    # 根据工作流、候选正文与修订次数决定需要模型审核、重新生成或完成。
    async def __call__(self, state: AgentState, runtime: Runtime[AgentRuntimeContext]) -> Command[WorkflowId | str]:
        messages = state.get("messages") or []
        active_workflow = state.get("active_workflow") or "task_agent"
        revision_count = int(state.get("revision_count") or 0)
        feedback_msg_id = state.get("review_feedback_msg_id") or ""

        if active_workflow == "fallback" or revision_count >= self.max_revisions:
            logger.info(
                "ReviewNode 放行输出",
                active_workflow=active_workflow,
                revision_count=revision_count,
            )
            return self._approve_command(messages, feedback_msg_id)

        candidate_msg = _find_latest_assistant_reply(messages)
        candidate_text = extract_message_text(candidate_msg.content).strip() if candidate_msg else ""
        if not candidate_text:
            return self._approve_command(messages, feedback_msg_id)

        tool_context = []
        for msg in reversed(messages):
            if isinstance(msg, HumanMessage) and not is_internal_message(msg):
                break
            if isinstance(msg, ToolMessage) and msg.name in {"ask_human", "search_knowledge_base"}:
                tool_context.append(f"{msg.name}: {extract_message_text(msg.content)}")

        verdict = await self._evaluate_reply(
            user_query=find_latest_user_query(messages),
            active_workflow=active_workflow,
            candidate_text=candidate_text,
            tool_context=tool_context[::-1],
            model_name=runtime.context.models.get("reviewer") if runtime.context else None,
        )
        if verdict.passed:
            logger.info(
                "ReviewNode 审核通过",
                active_workflow=active_workflow,
                revision_count=revision_count,
                comment=verdict.comment,
            )
            return self._approve_command(messages, feedback_msg_id, comment=verdict.comment)

        instruction = (
            verdict.revision_instruction.strip()
            or verdict.comment
            or "请完整、准确地正面回答用户的全部问题。"
        )
        return self._retry_command(
            active_workflow=active_workflow,
            revision_count=revision_count,
            candidate_msg=candidate_msg,
            previous_feedback_id=feedback_msg_id,
            comment=verdict.comment,
            instruction=instruction,
        )
