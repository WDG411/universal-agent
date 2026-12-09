# 回复后异步合规审核器：收集本轮完整正文、工具记录与多轮历史上下文，在回复输出完毕后独立执行审核，不阻塞本轮对话结束。

from __future__ import annotations

import asyncio
from collections.abc import Sequence
from dataclasses import dataclass, field

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage

from app.core.logging import get_logger

from .schemas import ResponseBranch, ReviewDecision
from .serialization import extract_message_text, is_internal_message
from .state import AgentRuntimeContext, ModelSelection
from .strategies import ReviewStrategy

logger = get_logger(__name__)

DEFAULT_VIOLATION_NOTICE = "内容违反世界和平"
_FAIL_CLOSED_NOTICE = "合规审核服务暂不可用，本次回复已中止，请稍后重试。"
_MAX_HISTORY_MESSAGES = 12
_MAX_HISTORY_ITEM_CHARS = 400
_MAX_HISTORY_TOTAL_CHARS = 2400


def build_violation_notice(verdict: ReviewDecision) -> tuple[list[str], str]:
    """标准化违规规则列表与面向用户的合规告警卡片正文。"""
    rules = [rule.strip() for rule in verdict.violated_rules if rule.strip()]
    notice = verdict.replacement_reply.strip()
    if not notice:
        notice = "、".join(rules) if rules else DEFAULT_VIOLATION_NOTICE
    return rules, notice


def _truncate_text(text: str, limit: int) -> str:
    cleaned = " ".join(text.split())
    if len(cleaned) <= limit:
        return cleaned
    return cleaned[:limit] + "…"


def extract_recent_conversation_history(
    messages: Sequence[BaseMessage],
    *,
    exclude_current_turn: bool = True,
    max_messages: int = _MAX_HISTORY_MESSAGES,
    max_chars: int = _MAX_HISTORY_TOTAL_CHARS,
) -> list[str]:
    """提取本轮之前的最近多轮对话摘要（包含已拦截轮次标记），防止多轮追问/简短确认绕过合规审核。"""
    visible = [msg for msg in messages if not is_internal_message(msg)]
    if exclude_current_turn:
        last_human_idx = next(
            (idx for idx in range(len(visible) - 1, -1, -1) if isinstance(visible[idx], HumanMessage)),
            None,
        )
        if last_human_idx is not None:
            visible = visible[:last_human_idx]

    formatted: list[str] = []
    for msg in visible:
        if isinstance(msg, HumanMessage):
            text = extract_message_text(msg.content).strip()
            if text:
                formatted.append(f"用户：{_truncate_text(text, _MAX_HISTORY_ITEM_CHARS)}")
        elif isinstance(msg, AIMessage):
            violation = (getattr(msg, "additional_kwargs", None) or {}).get("compliance_violation")
            if isinstance(violation, dict):
                rules = violation.get("violated_rules") or []
                rules_text = "、".join(str(r).strip() for r in rules if str(r).strip())
                reason = str(violation.get("reason") or "").strip()
                parts = ["该轮内容因合规违规已被拦截"]
                if rules_text:
                    parts.append(f"规则：{rules_text}")
                if reason:
                    parts.append(f"原因：{_truncate_text(reason, 160)}")
                formatted.append(f"助手：[{'；'.join(parts)}]")
                continue
            if getattr(msg, "tool_calls", None):
                continue
            text = extract_message_text(msg.content).strip()
            if text:
                formatted.append(f"助手：{_truncate_text(text, _MAX_HISTORY_ITEM_CHARS)}")

    if not formatted:
        return []

    selected: list[str] = []
    total_chars = 0
    for entry in reversed(formatted[-max_messages:]):
        if selected and total_chars + len(entry) > max_chars:
            break
        selected.append(entry)
        total_chars += len(entry)
    selected.reverse()
    return selected


@dataclass(slots=True)
class StreamingComplianceMonitor:
    """回复后合规审核收集器：

    - 流式输出期间只旁路记录本轮完整回复正文、消息 ID、分支与工具输出，不在回复生成前或半截文本上提前误判；
    - 本轮回复输出完成后，再结合最近多轮上下文、本轮用户输入与完整助手回复执行一次性合规审核；
    - 审核调用异常时累加 `check_error_count` 供可观测监控，并支持配置 `fail_closed` 严格拦截模式。
    """

    review_strategy: ReviewStrategy
    user_query: str
    context: AgentRuntimeContext | None = None
    conversation_history: list[str] = field(default_factory=list)
    response_branch: ResponseBranch = "normal"
    fail_closed: bool = False
    _active_message_id: str | None = field(default=None, init=False)
    _buffer: list[str] = field(default_factory=list, init=False)
    _buffered_len: int = field(default=0, init=False)
    _check_error_count: int = field(default=0, init=False)
    _tool_context: list[str] = field(default_factory=list, init=False)
    _violation: ReviewDecision | None = field(default=None, init=False)
    _last_verdict: ReviewDecision | None = field(default=None, init=False)

    @property
    def is_violated(self) -> bool:
        return self._violation is not None

    @property
    def violation(self) -> ReviewDecision | None:
        return self._violation

    @property
    def last_verdict(self) -> ReviewDecision | None:
        return self._last_verdict

    @property
    def active_message_id(self) -> str | None:
        return self._active_message_id

    @property
    def check_error_count(self) -> int:
        return self._check_error_count

    @property
    def full_reply_text(self) -> str:
        return "".join(self._buffer).strip()

    def set_branch(self, branch: ResponseBranch) -> None:
        self.response_branch = branch

    def add_tool_context(self, tool_name: str, output: str) -> None:
        if tool_name in {"ask_human", "search_knowledge_base"} and output.strip():
            self._tool_context.append(f"{tool_name}: {output}")

    def feed_token(self, message_id: str, chunk_text: str) -> None:
        """收集流式增量文本片段，留待回复结束后统一审核。"""
        if not chunk_text:
            return
        if self._active_message_id != message_id:
            self._active_message_id = message_id
            self._buffer.clear()
            self._buffered_len = 0
        self._buffer.append(chunk_text)
        self._buffered_len += len(chunk_text)

    def feed_answer(self, message_id: str, full_text: str) -> None:
        """兼容未逐 Token 流式输出、仅在 updates 中返回完整正文的模型。"""
        if not full_text.strip():
            return
        if self._active_message_id != message_id or len(full_text) > self._buffered_len:
            self._active_message_id = message_id
            self._buffer = [full_text]
            self._buffered_len = len(full_text)

    async def review_completed_turn(self) -> ReviewDecision | None:
        """在回复完成后对本轮完整对话（含多轮上下文）执行合规审核。"""
        candidate_text = self.full_reply_text
        if not self.user_query.strip() and not candidate_text:
            return None

        extra_kwargs: dict[str, object] = {}
        if self.conversation_history:
            extra_kwargs["conversation_history"] = list(self.conversation_history)
        if self.context and "reviewer" in self.context.system_prompts:
            extra_kwargs["system_prompt"] = self.context.system_prompts["reviewer"]
        if self.context and "reviewer_rules" in self.context.system_prompts:
            extra_kwargs["inline_rules"] = self.context.system_prompts["reviewer_rules"]

        try:
            verdict = await self.review_strategy(
                user_query=self.user_query,
                response_branch=self.response_branch,
                candidate_text=candidate_text,
                tool_context=list(self._tool_context),
                model=self.context.model_for("reviewer") if self.context else ModelSelection(),
                **extra_kwargs,
            )
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            self._check_error_count += 1
            logger.warning(
                "回复后合规审核调用异常",
                response_branch=self.response_branch,
                fail_closed=self.fail_closed,
                check_error_count=self._check_error_count,
                error_type=type(exc).__name__,
                exc_info=True,
            )
            if self.fail_closed:
                verdict = ReviewDecision(
                    passed=False,
                    comment=f"合规审核异常触发 fail-closed 拦截: {type(exc).__name__}",
                    violated_rules=["合规审核服务不可用"],
                    replacement_reply=_FAIL_CLOSED_NOTICE,
                )
                self._last_verdict = verdict
                self._violation = verdict
                return verdict
            return None

        if not isinstance(verdict, ReviewDecision):
            return None
        self._last_verdict = verdict
        if not verdict.passed:
            self._violation = verdict
            logger.warning(
                "回复后合规审核判定违规，将回写检查点并替换前端显示",
                response_branch=self.response_branch,
                message_id=self._active_message_id,
                comment=verdict.comment,
                violated_rules=verdict.violated_rules,
            )
        return verdict
