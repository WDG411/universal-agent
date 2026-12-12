"""回复后异步合规协调器（PostReplyComplianceCoordinator）：

独占「构建多轮上下文 → 异步合规审核 → 违规时争抢 RunGate 写锁 → 回写检查点 → 发布 ThreadEventBus」完整副作用闭环，
彻底与纯流式事件翻译器 GraphEventTranslator 解耦。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, Awaitable, Callable
from contextlib import AbstractAsyncContextManager, asynccontextmanager, nullcontext
import time
from typing import Any
from uuid import UUID

from langchain_core.messages import HumanMessage
from langgraph.graph.state import CompiledStateGraph

from app.common.prompts import DEFAULT_REVIEWER_INLINE_RULES
from app.core.config import settings
from app.core.logging import get_logger

from .concurrency import RunGate
from .engine.checkpoint_writer import persist_compliance_violation
from .engine.compliance_monitor import StreamingComplianceMonitor, extract_recent_conversation_history
from .engine.model_strategies import ModelReviewStrategy
from .engine.prompts.reviewer import load_review_policies
from .engine.router import find_latest_user_query
from .engine.serialization import extract_message_text
from .engine.state import AgentRuntimeContext
from .engine.strategies import ReviewStrategy
from .engine.stream import RunExecutionSummary
from .engine.turn_timing import latest_assistant_reply
from .exceptions import ThreadBusyError
from .mq_handlers import enqueue_compliance_check_event
from .thread_events import ThreadEventBus

logger = get_logger(__name__)

ComplianceViolationCallback = Callable[[UUID, str, dict[str, Any]], Awaitable[None]]
CheckpointWriteLockFactory = Callable[[UUID], AbstractAsyncContextManager[Any]]
BackgroundTaskSpawner = Callable[[Awaitable[None]], asyncio.Task[None]]

_CHECKPOINT_LOCK_WAIT_SECONDS = 30.0
_CHECKPOINT_LOCK_POLL_SECONDS = 0.25


def _has_active_review_rules(
    review_strategy: ReviewStrategy,
    context: AgentRuntimeContext | None,
) -> bool:
    """判断当前策略是否存在有效审核规则或显式审核配置（自定义规则/提示词/模型或策略目录下的规则文件）。"""
    if not isinstance(review_strategy, ModelReviewStrategy):
        return True
    if context is not None:
        if context.system_prompts and (
            str(context.system_prompts.get("reviewer_rules") or "").strip()
            or str(context.system_prompts.get("reviewer") or "").strip()
        ):
            return True
        if context.models and str(context.models.get("reviewer") or "").strip():
            return True
    if DEFAULT_REVIEWER_INLINE_RULES.strip():
        return True
    return bool(load_review_policies(review_strategy.policy_dir))


def should_skip_post_reply_review(
    review_strategy: ReviewStrategy,
    context: AgentRuntimeContext | None,
    *,
    voice_mode: bool = False,
) -> bool:
    """短路判断：语音连麦默认关闭审核（REVIEW_VOICE_ENABLED=False），无自定义规则时跳过无谓 LLM 审核。"""
    if voice_mode and not settings.review.voice_enabled:
        return True
    if settings.review.skip_when_no_rules and not _has_active_review_rules(review_strategy, context):
        return True
    return False


def make_run_gate_write_lock(
    gate: RunGate,
    *,
    wait_seconds: float = _CHECKPOINT_LOCK_WAIT_SECONDS,
    poll_seconds: float = _CHECKPOINT_LOCK_POLL_SECONDS,
) -> CheckpointWriteLockFactory:
    """构造基于 RunGate 的检查点写锁工厂：仅在违规回写前短暂争抢会话锁，避免与新一轮对话并发写检查点。"""

    @asynccontextmanager
    async def _lock(thread_id: UUID) -> AsyncGenerator[None, None]:
        deadline = time.monotonic() + wait_seconds
        while True:
            try:
                async with gate.reserve(thread_id):
                    yield
                    return
            except ThreadBusyError:
                if time.monotonic() >= deadline:
                    logger.warning("后台合规回写等待会话锁超时，放弃本次回写", thread_id=str(thread_id))
                    raise
                await asyncio.sleep(poll_seconds)

    return _lock


class PostReplyComplianceCoordinator:
    """管理回复后异步合规审核任务生命周期、检查点回写锁与前端违规替换通知。"""

    def __init__(
        self,
        *,
        gate: RunGate | None = None,
        thread_events: ThreadEventBus | None = None,
        spawn_task: BackgroundTaskSpawner | None = None,
    ) -> None:
        self._gate = gate
        self._thread_events = thread_events
        self._spawn_task = spawn_task
        self._tasks: set[asyncio.Task[None]] = set()

    def _track_task(self, coro: Awaitable[None]) -> asyncio.Task[None]:
        task = self._spawn_task(coro) if self._spawn_task is not None else asyncio.create_task(coro)
        self._tasks.add(task)
        task.add_done_callback(self._tasks.discard)
        return task

    async def wait_all(self, timeout: float | None = 10.0) -> None:
        """等待在途的回复后异步合规审核任务完成（用于测试断言与进程优雅停机）。"""
        pending = tuple(self._tasks)
        if not pending:
            return
        if timeout is None:
            await asyncio.gather(*pending, return_exceptions=True)
            return
        await asyncio.wait(pending, timeout=timeout)

    def schedule(
        self,
        *,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        summary: RunExecutionSummary,
        snapshot: Any,
        review_strategy: ReviewStrategy,
        context: AgentRuntimeContext | None = None,
        incoming_user_message: HumanMessage | None = None,
        checkpoint_write_lock: CheckpointWriteLockFactory | None = None,
        on_compliance_violation: ComplianceViolationCallback | None = None,
        user_id: int | None = None,
        voice_mode: bool = False,
    ) -> asyncio.Task[None] | None:
        """根据结构化执行摘要与检查点快照派发后台异步合规审核任务（命中短路策略时直接跳过）。"""
        if should_skip_post_reply_review(review_strategy, context, voice_mode=voice_mode):
            return None

        values = snapshot.values if snapshot is not None and isinstance(snapshot.values, dict) else {}
        messages = list(values.get("messages") or [])

        user_query = ""
        if incoming_user_message is not None:
            user_query = extract_message_text(incoming_user_message.content)
        if not user_query:
            user_query = find_latest_user_query(messages)

        monitor = StreamingComplianceMonitor(
            review_strategy=review_strategy,
            user_query=user_query,
            context=context,
            response_branch=summary.response_branch or "normal",
        )
        monitor.conversation_history = extract_recent_conversation_history(messages, exclude_current_turn=True)
        for tool_name, tool_output in summary.tool_contexts:
            monitor.add_tool_context(tool_name, tool_output)

        latest_ai = latest_assistant_reply(messages)
        target_message_id = summary.final_message_id or (
            str(latest_ai.id) if latest_ai is not None and latest_ai.id else ""
        )
        reply_text = summary.reply_text
        if not reply_text and latest_ai is not None:
            reply_text = extract_message_text(latest_ai.content)
        if reply_text.strip():
            monitor.feed_answer(target_message_id or f"msg_{summary.run_id}", reply_text)

        lock_factory = checkpoint_write_lock
        if lock_factory is None and self._gate is not None:
            lock_factory = make_run_gate_write_lock(self._gate)

        resolved_user_id = user_id if user_id is not None else (context.user_id if context is not None else None)

        if settings.rabbitmq.enabled and reply_text.strip():
            async def _enqueue_to_outbox() -> None:
                try:
                    await enqueue_compliance_check_event(
                        run_id=summary.run_id,
                        thread_id=str(summary.thread_id),
                        user_id=resolved_user_id,
                        user_query=user_query,
                        reply_text=reply_text,
                        target_message_id=target_message_id,
                        response_branch=summary.response_branch or "normal",
                        conversation_history=list(monitor.conversation_history),
                        tool_contexts=list(summary.tool_contexts),
                    )
                except Exception:
                    logger.warning(
                        "合规审核事件写入 Outbox 失败，回退进程内异步审核",
                        run_id=summary.run_id,
                        thread_id=str(summary.thread_id),
                        exc_info=True,
                    )
                    await self._run_review(
                        graph=graph,
                        config=config,
                        summary=summary,
                        monitor=monitor,
                        target_message_id=target_message_id,
                        incoming_user_message=incoming_user_message,
                        lock_factory=lock_factory,
                        on_compliance_violation=on_compliance_violation,
                        user_id=resolved_user_id,
                    )

            return self._track_task(_enqueue_to_outbox())

        coro = self._run_review(
            graph=graph,
            config=config,
            summary=summary,
            monitor=monitor,
            target_message_id=target_message_id,
            incoming_user_message=incoming_user_message,
            lock_factory=lock_factory,
            on_compliance_violation=on_compliance_violation,
            user_id=resolved_user_id,
        )
        return self._track_task(coro)

    async def _run_review(
        self,
        *,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        summary: RunExecutionSummary,
        monitor: StreamingComplianceMonitor,
        target_message_id: str,
        incoming_user_message: HumanMessage | None,
        lock_factory: CheckpointWriteLockFactory | None,
        on_compliance_violation: ComplianceViolationCallback | None,
        user_id: int | None,
    ) -> None:
        try:
            verdict = await monitor.review_completed_turn()
            if verdict is None or verdict.passed:
                # 回复结束时 persist_turn_completed 已落盘 review_passed=True，放行直接跳过 RunGate 写锁
                return

            lock_cm = lock_factory(summary.thread_id) if lock_factory is not None else nullcontext()
            async with lock_cm:
                payload = await persist_compliance_violation(
                    graph,
                    config,
                    verdict=verdict,
                    target_message_id=target_message_id,
                    incoming_user_message=incoming_user_message,
                )

            if on_compliance_violation is not None:
                await on_compliance_violation(summary.thread_id, summary.run_id, payload)
            elif self._thread_events is not None and user_id is not None:
                await self._thread_events.publish(
                    user_id,
                    "compliance_violation",
                    {
                        "thread_id": str(summary.thread_id),
                        "run_id": summary.run_id,
                        **payload,
                    },
                )
        except asyncio.CancelledError:
            raise
        except Exception:
            logger.warning(
                "回复后后台合规审核或回写失败",
                run_id=summary.run_id,
                thread_id=str(summary.thread_id),
                target_message_id=target_message_id,
                exc_info=True,
            )


__all__ = [
    "BackgroundTaskSpawner",
    "CheckpointWriteLockFactory",
    "ComplianceViolationCallback",
    "PostReplyComplianceCoordinator",
    "make_run_gate_write_lock",
    "should_skip_post_reply_review",
]
