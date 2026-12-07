# 并行流式合规审查器：用户发起请求时立即并行送审输入，流式输出期间按过程 Token 增量持续送审，任一阶段判定违规即立刻中断。

from __future__ import annotations

import asyncio
from contextlib import suppress
from dataclasses import dataclass, field

from app.core.logging import get_logger

from .schemas import ResponseBranch, ReviewDecision
from .state import AgentRuntimeContext, ModelSelection
from .strategies import ReviewStrategy

logger = get_logger(__name__)

DEFAULT_VIOLATION_NOTICE = "内容违反世界和平"
_FAIL_CLOSED_NOTICE = "合规审核服务暂不可用，本次回复已中止，请稍后重试。"
_FIRST_CHECK_MIN_CHARS = 80
_SENTENCE_CHECK_MIN_CHARS = 40
_NEXT_CHECK_DELTA_CHARS = 160
_MAX_MID_STREAM_CHECKS = 5
_SENTENCE_BREAKS = ("\n\n", "\n", "。", "！", "？", ".", "!", "?")


def build_violation_notice(verdict: ReviewDecision) -> tuple[list[str], str]:
    """标准化违规规则列表与面向用户的合规告警卡片正文。"""
    rules = [rule.strip() for rule in verdict.violated_rules if rule.strip()]
    notice = verdict.replacement_reply.strip()
    if not notice:
        notice = "、".join(rules) if rules else DEFAULT_VIOLATION_NOTICE
    return rules, notice


@dataclass(slots=True)
class StreamingComplianceMonitor:
    """全链路并行流式合规监护器：

    - 请求启动时立即异步送审用户输入，与路由和主回复模型并发执行；
    - 流式输出期间将增量 Token 旁路喂入，达到 40~80 字（句末或定长）及后续每增 160 字时即刻并行送审；
    - 任一阶段审核返回 `passed=False` 立即置位 `violation_event` 中断生成，无需等待完整输出；
    - 仅当输入审核与全部过程审核均未判定违规时，在流自然结束时对未审尾部做一次收口核验；
    - 审核调用异常时累加 `check_error_count` 供可观测监控，并支持配置 `fail_closed` 严格拦截模式。
    """

    review_strategy: ReviewStrategy
    user_query: str
    context: AgentRuntimeContext | None = None
    response_branch: ResponseBranch = "normal"
    fail_closed: bool = False
    violation_event: asyncio.Event = field(default_factory=asyncio.Event, init=False)
    _active_message_id: str | None = field(default=None, init=False)
    _buffer: list[str] = field(default_factory=list, init=False)
    _buffered_len: int = field(default=0, init=False)
    _last_checked_len: int = field(default=0, init=False)
    _mid_stream_checks: int = field(default=0, init=False)
    _check_error_count: int = field(default=0, init=False)
    _input_check_started: bool = field(default=False, init=False)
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

    @property
    def check_error_count(self) -> int:
        return self._check_error_count

    def set_branch(self, branch: ResponseBranch) -> None:
        self.response_branch = branch

    def add_tool_context(self, tool_name: str, output: str) -> None:
        if tool_name in {"ask_human", "search_knowledge_base"} and output.strip():
            self._tool_context.append(f"{tool_name}: {output}")

    def _current_text(self) -> str:
        return "".join(self._buffer)

    def _record_violation(self, verdict: ReviewDecision, *, checked_chars: int) -> None:
        if self._violation is None:
            self._violation = verdict
            self.violation_event.set()
            logger.warning(
                "并行合规审核触发违规拦截，立即中断输出",
                response_branch=self.response_branch,
                comment=verdict.comment,
                violated_rules=verdict.violated_rules,
                checked_chars=checked_chars,
            )

    def start_input_check(self) -> None:
        """在用户请求发起时立即并行启动用户输入合规审核，不阻塞主图执行。"""
        if self.is_violated or self._input_check_started or not self.user_query.strip():
            return
        self._input_check_started = True
        self._inflight_task = asyncio.create_task(self._run_check(""))

    def feed_token(self, message_id: str, chunk_text: str) -> None:
        """接收一份流式增量副本；若满足增量阈值且当前无在途审核，则并行拉起过程 Token 审核任务。"""
        if self.is_violated or not chunk_text:
            return
        if self._active_message_id != message_id:
            self._active_message_id = message_id
            self._buffer.clear()
            self._buffered_len = 0
            self._last_checked_len = 0
        self._buffer.append(chunk_text)
        self._buffered_len += len(chunk_text)
        self._maybe_schedule_check(chunk_text)

    def feed_answer(self, message_id: str, full_text: str) -> None:
        """兼容未逐 Token 流式输出、仅在 updates 中返回完整正文的模型。"""
        if self.is_violated or not full_text.strip():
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
            elif self._buffered_len >= _SENTENCE_CHECK_MIN_CHARS and any(
                sep in latest_chunk for sep in _SENTENCE_BREAKS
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
        except Exception as exc:  # noqa: BLE001
            self._check_error_count += 1
            logger.warning(
                "并行合规审核调用异常",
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
                self._record_violation(verdict, checked_chars=len(candidate_text))
                return verdict
            return None
        if not isinstance(verdict, ReviewDecision):
            return None
        self._last_verdict = verdict
        if not verdict.passed:
            self._record_violation(verdict, checked_chars=len(candidate_text))
        return verdict

    async def finalize_check(self) -> ReviewDecision | None:
        """主回复流自然结束后等待在途审核，仅在尚未判定违规且存在未审正文时做收口核验。"""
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
