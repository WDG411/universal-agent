"""策略返回判定或模型，图节点负责更新状态和选择下一步。"""

from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any, Protocol

from langchain_core.language_models import BaseChatModel
from langchain_core.runnables import Runnable

from .schemas import ResponseBranch, ReviewDecision, RouteDecision
from .state import ModelSelection, WorkflowModelRole

ChatModel = BaseChatModel | Runnable[Any, Any]
AgentModelResolver = Callable[[WorkflowModelRole, ModelSelection], ChatModel]
ReplyModelStrategy = Callable[[ResponseBranch, ModelSelection], ChatModel]


class IntentStrategy(Protocol):
    async def __call__(
        self,
        user_query: str,
        previous_reply: str,
        *,
        needs_title: bool,
        model: ModelSelection,
        system_prompt: str | None = None,
    ) -> RouteDecision: ...


class ReviewStrategy(Protocol):
    async def __call__(
        self,
        *,
        user_query: str,
        response_branch: ResponseBranch,
        candidate_text: str,
        tool_context: list[str],
        model: ModelSelection,
        conversation_history: Sequence[str] | None = None,
        system_prompt: str | None = None,
        inline_rules: str | None = None,
    ) -> ReviewDecision: ...


@dataclass(frozen=True, slots=True)
class WorkflowStrategies:
    intent: IntentStrategy
    reply_model: ReplyModelStrategy
    review: ReviewStrategy
