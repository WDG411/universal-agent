# 从意图策略接收判断，更新当轮状态并选择回复分支。

from langchain_core.messages import AIMessage, BaseMessage
from langgraph.runtime import Runtime
from langgraph.types import Command

from app.core.logging import get_logger

from .retrieval_policy import explicitly_requests_retrieval
from .schemas import ResponseBranch, RouteDecision
from .serialization import extract_message_text
from .state import AgentRuntimeContext, AgentState, ModelSelection
from .strategies import IntentStrategy
from .turn_timing import latest_user_message

logger = get_logger(__name__)


# 从后向前取真实用户输入，忽略审核节点补入的内部消息。
def find_latest_user_query(messages: list[BaseMessage]) -> str:
    message = latest_user_message(messages)
    return extract_message_text(message.content) if message is not None else ""


# 只取上一轮最终答复的短摘要，供意图识别理解追问或指代。
def _previous_reply(messages: list[BaseMessage]) -> str:
    for message in reversed(messages[:-1]):
        if isinstance(message, AIMessage) and not message.tool_calls:
            text = extract_message_text(message.content).strip()
            if text:
                return text[:300]
    return ""


# 压缩空白、移除边缘标点，使模型标题或用户输入都可直接显示在侧栏。
def _short_title(text: str, limit: int) -> str:
    compact = " ".join(text.split())
    return compact.strip("。！？!?.，,：:\"'“”‘’《》【】 ")[:limit].rstrip()


class IntentRouter:
    """根据本轮意图在闲聊和正常回复中选择一个分支。"""

    def __init__(self, strategy: IntentStrategy) -> None:
        self._strategy = strategy

    async def __call__(
        self,
        state: AgentState,
        runtime: Runtime[AgentRuntimeContext],
    ) -> Command[ResponseBranch]:
        messages = state.get("messages") or []
        context = runtime.context
        needs_title = context.needs_title if context else False
        user_query = find_latest_user_query(messages)
        decision: RouteDecision | None
        try:
            extra_kwargs = (
                {"system_prompt": context.system_prompts["router"]}
                if context and "router" in context.system_prompts
                else {}
            )
            decision = await self._strategy(
                user_query,
                _previous_reply(messages),
                needs_title=needs_title,
                model=context.model_for("router") if context else ModelSelection(),
                **extra_kwargs,
            )
        except Exception:  # noqa: BLE001
            logger.warning("意图识别失败，进入正常分支", exc_info=True)
            decision = None
        if not isinstance(decision, RouteDecision):
            decision = RouteDecision(branch="normal", reason="意图模型暂不可用")

        # 仅当用户本轮已启用知识库且显式要求检索时，强制进入绑定检索工具的正常分支。
        has_kb = bool(context and context.kb_ids)
        branch: ResponseBranch = "normal" if (has_kb and explicitly_requests_retrieval(user_query)) else decision.branch
        title = ""
        if needs_title:
            title = _short_title(decision.title or "", 20) or _short_title(user_query, 16) or "新会话"

        logger.info("意图识别完成", branch=branch, reason=decision.reason)
        return Command(
            update={
                "response_branch": branch,
                "suggested_title": title,
                "revision_count": 0,
                "review_passed": False,
                "review_comment": "",
                "review_violated_rules": [],
                "review_feedback_msg_id": "",
            },
            goto=branch,
        )
