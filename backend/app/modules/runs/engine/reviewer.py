# 对工作流输出执行单次合规审核。未违规直接放行，违规时撤回原草稿并替换为合规拦截说明，不再打回重答。

from uuid import uuid4  # 生成独立的随机标识。

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, RemoveMessage, ToolMessage
from langgraph.runtime import Runtime  # 接收节点运行时注入的上下文。

from app.core.logging import get_logger  # 获取结构化日志器。

from .router import find_latest_user_query
from .schemas import ReviewDecision
from .serialization import extract_message_text, is_internal_message
from .state import AgentRuntimeContext, AgentState, ModelSelection
from .strategies import ReviewStrategy
from .turn_timing import complete_turn_message, latest_assistant_reply

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。

DEFAULT_BLOCKED_REPLY = "当前回复因触发系统合规规则已被拦截，无法展示。"


class OutputReviewer:  # 对候选答案执行单次规则与使用条款合规审核，直接结束本轮图执行。
    """审核两个回复分支的候选答案是否违反规则说明与使用条款，不打回重答。"""

    def __init__(self, strategy: ReviewStrategy) -> None:
        self._strategy = strategy

    # 提交合规通过状态与轮次耗时，顺手清理历史检查点可能遗留的内部反馈消息。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _approve_update(
        messages: list[BaseMessage],
        feedback_msg_id: str,
        comment: str = "",
    ) -> dict[str, object]:
        patch_messages: list[BaseMessage] = [RemoveMessage(id=feedback_msg_id)] if feedback_msg_id else []  # 设置patch_messages并声明其类型。
        completed_turn = complete_turn_message(messages)  # complete_turn_message 的结果，结果存入completed_turn。
        if completed_turn is not None:  # 仅当条件成立时执行：completed_turn不指向空值。
            patch_messages.append(completed_turn)  # 把当前项追加到末尾。
        update: dict[str, object] = {  # 设置update并声明其类型。
            "messages": patch_messages,  # 将消息序列加入当前映射。
            "review_passed": True,  # 将review_passed加入当前映射。
            "review_violated_rules": [],  # 清空违规规则记录。
            "review_feedback_msg_id": "",  # 将review_feedback_msg_id加入当前映射。
        }  # 结束当前键值映射。
        if comment:  # 仅当条件成立时执行：comment。
            update["review_comment"] = comment  # 设置update['review_comment']。
        return update  # 返回状态更新，随后经由静态边结束图执行。

    # 撤回违规草稿并写入合规替代回复，记录命中条款与轮次耗时后直接结束。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _block_update(
        *,
        messages: list[BaseMessage],
        candidate_msg: AIMessage | None,
        previous_feedback_id: str,
        verdict: ReviewDecision,
    ) -> dict[str, object]:
        patch_messages: list[BaseMessage] = []  # 设置patch_messages并声明其类型。
        if candidate_msg and candidate_msg.id:  # 仅当条件成立时执行：candidate_msg且candidate_msg的 id。
            patch_messages.append(RemoveMessage(id=candidate_msg.id))  # 通知前端与检查点撤回违规草稿。
        if previous_feedback_id:  # 仅当条件成立时执行：previous_feedback_id。
            patch_messages.append(RemoveMessage(id=previous_feedback_id))  # 把当前项追加到末尾。

        violated_rules = [rule.strip() for rule in verdict.violated_rules if rule.strip()]
        replacement_text = verdict.replacement_reply.strip()
        if not replacement_text:
            if violated_rules:
                replacement_text = f"当前回复因违反系统规则（{'、'.join(violated_rules)}）已被拦截，无法展示。"
            else:
                replacement_text = DEFAULT_BLOCKED_REPLY

        patch_messages.append(
            AIMessage(
                id=f"review_blocked_{uuid4().hex[:12]}",
                content=replacement_text,
                additional_kwargs={
                    "review_blocked": True,
                    "violated_rules": violated_rules,
                },
            )
        )
        completed_turn = complete_turn_message(messages)  # 记录本轮耗时。
        if completed_turn is not None:  # 仅当条件成立时执行：completed_turn不指向空值。
            patch_messages.append(completed_turn)  # 把当前项追加到末尾。

        return {
            "messages": patch_messages,
            "review_passed": False,
            "review_comment": verdict.comment,
            "review_violated_rules": violated_rules,
            "review_feedback_msg_id": "",
        }

    # 对最终候选答案执行单次规则与条款合规检查，通过则放行，违规则直接拦截替换。
    async def __call__(self, state: AgentState, runtime: Runtime[AgentRuntimeContext]) -> dict[str, object]:
        messages = state.get("messages") or []  # 设置消息序列。
        response_branch = state.get("response_branch", "normal")  # 查找指定键并允许按默认值处理缺失，结果存入response_branch。
        feedback_msg_id = state.get("review_feedback_msg_id") or ""  # 兼容历史检查点可能残留的内部反馈 ID。

        candidate_msg = latest_assistant_reply(messages)
        candidate_text = extract_message_text(candidate_msg.content).strip() if candidate_msg else ""  # 按当前条件为candidate_text选择对应值。
        if not candidate_text:  # 仅当条件成立时执行：未满足candidate_text。
            return self._approve_update(messages, feedback_msg_id)  # 返回_approve_update 的结果。

        tool_context = []  # 设置tool_context。
        for msg in reversed(messages):  # 逐项处理从末尾向前遍历中的 msg。
            if isinstance(msg, HumanMessage) and not is_internal_message(msg):  # 仅当条件成立时执行：isinstance 的结果且未满足is_internal_message 的结果。
                break  # 已取得所需结果，结束当前循环。
            if isinstance(msg, ToolMessage) and msg.name in {"ask_human", "search_knowledge_base"}:  # 仅当条件成立时执行：isinstance 的结果且msg的 name属于去重集合。
                tool_context.append(f"{msg.name}: {extract_message_text(msg.content)}")  # 把当前项追加到末尾。

        context = runtime.context
        verdict: ReviewDecision | None
        try:
            extra_kwargs: dict[str, str] = {}
            if context and "reviewer" in context.system_prompts:
                extra_kwargs["system_prompt"] = context.system_prompts["reviewer"]
            if context and "reviewer_rules" in context.system_prompts:
                extra_kwargs["inline_rules"] = context.system_prompts["reviewer_rules"]
            verdict = await self._strategy(
                user_query=find_latest_user_query(messages),
                response_branch=response_branch,
                candidate_text=candidate_text,
                tool_context=tool_context[::-1],
                model=context.model_for("reviewer") if context else ModelSelection(),
                **extra_kwargs,
            )
        except Exception:  # noqa: BLE001
            logger.warning("ReviewNode 合规审核调用异常，默认放行候选回复", response_branch=response_branch, exc_info=True)
            verdict = None
        if not isinstance(verdict, ReviewDecision):
            verdict = ReviewDecision(passed=True, comment="审核模型异常，默认放行")
        if verdict.passed:  # 仅当条件成立时执行：verdict的 passed。
            logger.info(  # 记录关键运行进展。
                "ReviewNode 合规审核通过",  # 提供当前调用所需的文本或标识。
                response_branch=response_branch,  # 为调用传入 response_branch。
                comment=verdict.comment,  # 为调用传入 comment。
            )  # 结束参数声明，进入函数体。
            return self._approve_update(messages, feedback_msg_id, comment=verdict.comment)  # 返回_approve_update 的结果。

        logger.warning(  # 记录需要排查的情况。
            "ReviewNode 合规审核未通过，拦截并替换候选回复",  # 提供当前调用所需的文本或标识。
            response_branch=response_branch,  # 为调用传入 response_branch。
            comment=verdict.comment,  # 为调用传入 comment。
            violated_rules=verdict.violated_rules,  # 为调用传入 violated_rules。
        )  # 结束参数声明，进入函数体。
        return self._block_update(
            messages=messages,
            candidate_msg=candidate_msg,
            previous_feedback_id=feedback_msg_id,
            verdict=verdict,
        )
