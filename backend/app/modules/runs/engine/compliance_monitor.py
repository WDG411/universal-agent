# 并行流式合规审查器：与主回复模型并发运行，实时接收流式副本，一旦命中违规立即触发中断信号。

from __future__ import annotations

import asyncio
from contextlib import suppress
from dataclasses import dataclass, field

from app.core.logging import get_logger

from .model_strategies import ModelReviewStrategy
from .prompts import has_active_review_rules
from .schemas import ResponseBranch, ReviewDecision
from .state import AgentRuntimeContext, ModelSelection
from .strategies import ReviewStrategy

logger = get_logger(__name__)

DEFAULT_VIOLATION_NOTICE = "该回复因违反系统规则或使用条款已被中断并隐藏"
_FIRST_CHECK_MIN_CHARS = 400
_PARAGRAPH_CHECK_MIN_CHARS = 240
_NEXT_CHECK_DELTA_CHARS = 600
_MAX_MID_STREAM_CHECKS = 3
_PARAGRAPH_BREAKS = ("\n\n", "。", "！", "？")


def build_violation_notice(verdict: ReviewDecision) -> tuple[list[str], str]:
    """标准化违规规则列表与面向用户的合规告警卡片正文。"""
    rules = [rule.strip() for rule in verdict.violated_rules if rule.strip()]
    notice = verdict.replacement_reply.strip()
    if not notice:
        if rules:
            notice = f"该回复因触发系统规则（{'、'.join(rules)}）已被中断并隐藏"
        else:
            notice = DEFAULT_VIOLATION_NOTICE
    return rules, notice


@dataclass(slots=True)
class StreamingComplianceMonitor:
    """流式输出并行合规监护器（类 ChatGPT 实时风控机制）：

    - 若未配置任何自定义规则条款（`reviewer_rules` / `policies/*.md` / 自定义 `reviewer` 提示词），直接跳过模型审核；
    - 已配置规则时，主模型逐 Token 直出前端的同时将文本副本旁路喂入本监护器；
    - 达到较大语义窗口阈值（首段 240~400 字、后续每增 600 字，单轮流式最多 3 次）时异步拉起审核；
    - 一旦任意一次并行审核判定 `passed=False`，立即置位 `violation_event` 中断生成并下发违规卡片信号；
    - 生成自然结束时对剩余尾部文本补做一次收口核验。
    """

    review_strategy: ReviewStrategy
    user_query: str
    context: AgentRuntimeContext | None = None
    response_branch: ResponseBranch = "normal"
    violation_event: asyncio.Event = field(default_factory=asyncio.Event, init=False)
    _active_message_id: str | None = field(default=None, init=False)
    _buffer: list[str] = field(default_factory=list, init=False)
    _buffered_len: int = field(default=0, init=False)
    _last_checked_len: int = field(default=0, init=False)
    _mid_stream_checks: int = field(default=0, init=False)
    _tool_context: list[str] = field(default_factory=list, init=False)
    _inflight_task: asyncio.Task[ReviewDecision | None] | None = field(default=None, init=False)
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

    def _should_skip_review(self) -> bool:
        """真实模型策略在尚未配置任何规则说明与使用条款时直接放行，避免空跑与误报。"""
        if not isinstance(self.review_strategy, ModelReviewStrategy):
            return False
        prompts = self.context.system_prompts if self.context else {}
        return not has_active_review_rules(
            self.review_strategy.policy_dir,
            base_prompt=prompts.get("reviewer"),
            inline_rules=prompts.get("reviewer_rules"),
        )

    def set_branch(self, branch: ResponseBranch) -> None:
        self.response_branch = branch

    def add_tool_context(self, tool_name: str, output: str) -> None:
        if tool_name in {"ask_human", "search_knowledge_base"} and output.strip():
            self._tool_context.append(f"{tool_name}: {output}")

    def _current_text(self) -> str:
        return "".join(self._buffer)

    def feed_token(self, message_id: str, chunk_text: str) -> None:
        """接收一份流式增量副本；若满足增量阈值且当前无在途审核，则并行拉起异步审核任务。"""
        if self.is_violated or not chunk_text or self._should_skip_review():
            return
        if self._active_message_id != message_id:
            self._active_message_id = message_id
            self._buffer.clear()
            self._buffered_len = 0
            self._last_checked_len = 0
            self._mid_stream_checks = 0
        self._buffer.append(chunk_text)
        self._buffered_len += len(chunk_text)
        self._maybe_schedule_check(chunk_text)

    def feed_answer(self, message_id: str, full_text: str) -> None:
        """兼容未逐 Token 流式输出、仅在 updates 中返回完整正文的模型。"""
        if self.is_violated or not full_text.strip() or self._should_skip_review():
            return
        if self._active_message_id != message_id or len(full_text) > self._buffered_len:
            self._active_message_id = message_id
            self._buffer = [full_text]
            self._buffered_len = len(full_text)

    def _maybe_schedule_check(self, latest_chunk: str) -> None:
        if self._mid_stream_checks >= _MAX_MID_STREAM_CHECKS:
            return
        if self._inflight_task is not None and not self._inflight_task.done():
            return
        should_trigger = False
        if self._last_checked_len == 0:
            if self._buffered_len >= _FIRST_CHECK_MIN_CHARS:
                should_trigger = True
            elif self._buffered_len >= _PARAGRAPH_CHECK_MIN_CHARS and any(
                sep in latest_chunk for sep in _PARAGRAPH_BREAKS
            ):
                should_trigger = True
        elif self._buffered_len - self._last_checked_len >= _NEXT_CHECK_DELTA_CHARS:
            should_trigger = True

        if should_trigger:
            snapshot = self._current_text().strip()
            if snapshot:
                self._last_checked_len = self._buffered_len
                self._mid_stream_checks += 1
                self._inflight_task = asyncio.create_task(self._run_check(snapshot))

    async def _run_check(self, candidate_text: str) -> ReviewDecision | None:
        extra_kwargs: dict[str, str] = {}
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
        except Exception:  # noqa: BLE001
            logger.warning(
                "并行合规审核调用异常，默认放行当前片段",
                response_branch=self.response_branch,
                exc_info=True,
            )
            return None
        if not isinstance(verdict, ReviewDecision):
            return None
        self._last_verdict = verdict
        if not verdict.passed and self._violation is None:
            self._violation = verdict
            self.violation_event.set()
            logger.warning(
                "并行合规审核触发违规拦截，立即中断输出",
                response_branch=self.response_branch,
                comment=verdict.comment,
                violated_rules=verdict.violated_rules,
                checked_chars=len(candidate_text),
            )
        return verdict

    async def finalize_check(self) -> ReviewDecision | None:
        """主回复流自然结束后等待在途审核并对未审尾部做收口核验。"""
        if self._should_skip_review():
            return ReviewDecision(passed=True, comment="未配置自定义合规规则，默认放行")

        if self._inflight_task is not None:
            with suppress(asyncio.CancelledError):
                await self._inflight_task
            self._inflight_task = None

        if self._violation is not None:
            return self._violation

        full_text = self._current_text().strip()
        if not full_text:
            return self._last_verdict

        if self._buffered_len > self._last_checked_len or self._last_verdict is None:
            self._last_checked_len = self._buffered_len
            verdict = await self._run_check(full_text)
            if self._violation is not None:
                return self._violation
            return verdict

        return self._last_verdict

    async def aclose(self) -> None:
        """取消未完成的后台审核任务，防止协程泄漏。"""
        task = self._inflight_task
        self._inflight_task = None
        if task is not None and not task.done():
            task.cancel()
            with suppress(asyncio.CancelledError):
                await task
