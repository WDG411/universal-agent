"""将意图和审核策略适配为 LangChain 结构化调用。"""

from dataclasses import dataclass
from pathlib import Path
from typing import TypeVar

from langchain_core.messages import HumanMessage, SystemMessage
from pydantic import BaseModel

from .prompts import ROUTER_SYSTEM_PROMPT, build_reviewer_system_prompt
from .schemas import ResponseBranch, ReviewDecision, RouteDecision
from .state import ModelSelection
from .strategies import AgentModelResolver, ChatModel

Decision = TypeVar("Decision", bound=BaseModel)


async def _decide(
    model: ChatModel,
    schema: type[Decision],
    system_prompt: str,
    user_prompt: str,
) -> Decision:
    structured = getattr(model, "with_structured_output", None)
    if not callable(structured):
        raise TypeError("当前模型不支持结构化判定")
    decision = await structured(schema).ainvoke(
        [SystemMessage(content=system_prompt), HumanMessage(content=user_prompt)],
        config={"tags": ["nostream"]},
    )
    if not isinstance(decision, schema):
        raise ValueError(f"模型未返回有效的 {schema.__name__}")
    return decision


@dataclass(frozen=True, slots=True)
class ModelIntentStrategy:
    resolve_model: AgentModelResolver

    async def __call__(
        self,
        user_query: str,
        previous_reply: str,
        *,
        needs_title: bool,
        model: ModelSelection,
        system_prompt: str | None = None,
    ) -> RouteDecision:
        prompt = (
            f"上一轮答复摘要：{previous_reply or '无'}\n"
            f"需要标题：{'是' if needs_title else '否'}\n"
            f"用户输入：{user_query}"
        )
        effective_system_prompt = (system_prompt or "").strip() or ROUTER_SYSTEM_PROMPT
        return await _decide(self.resolve_model("router", model), RouteDecision, effective_system_prompt, prompt)


@dataclass(frozen=True, slots=True)
class ModelReviewStrategy:
    resolve_model: AgentModelResolver
    policy_dir: Path | None = None

    async def __call__(
        self,
        *,
        user_query: str,
        response_branch: ResponseBranch,
        candidate_text: str,
        tool_context: list[str],
        model: ModelSelection,
        system_prompt: str | None = None,
        inline_rules: str | None = None,
    ) -> ReviewDecision:
        if candidate_text.strip():
            prompt = f"用户输入：\n{user_query}\n\n助手回复：\n{candidate_text}"
        else:
            prompt = f"用户输入：\n{user_query}\n\n助手回复：（尚未生成，请先审核用户输入）"
        if tool_context:
            prompt += "\n\n工具记录：\n" + "\n\n".join(tool_context)
        effective_system_prompt = build_reviewer_system_prompt(
            self.policy_dir,
            base_prompt=system_prompt,
            inline_rules=inline_rules,
        )
        return await _decide(self.resolve_model("reviewer", model), ReviewDecision, effective_system_prompt, prompt)
