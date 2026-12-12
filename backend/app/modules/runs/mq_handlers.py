# 对话回复后合规审核事件发布与消费者：解耦 chat.compliance.check 到独立 Worker 进程异步执行。

from __future__ import annotations

from typing import Any

from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.mq import EventMessage, ROUTING_CHAT_COMPLIANCE_CHECK, enqueue_outbox_event

from .engine.compliance_monitor import StreamingComplianceMonitor
from .engine.model_strategies import ModelReviewStrategy
from .engine.strategies import ReviewStrategy

logger = get_logger(__name__)


async def enqueue_compliance_check_event(
    *,
    run_id: str,
    thread_id: str,
    user_id: int | None,
    user_query: str,
    reply_text: str,
    target_message_id: str,
    response_branch: str = "normal",
    conversation_history: list[tuple[str, str]] | None = None,
    tool_contexts: list[tuple[str, str]] | None = None,
) -> None:
    """将回复后合规审核任务写入事务性发件箱（infra.outbox_events）。"""
    payload: dict[str, Any] = {
        "run_id": run_id,
        "thread_id": thread_id,
        "user_id": user_id,
        "user_query": user_query,
        "reply_text": reply_text,
        "target_message_id": target_message_id,
        "response_branch": response_branch,
        "conversation_history": [[role, text] for role, text in (conversation_history or [])],
        "tool_contexts": [[name, out] for name, out in (tool_contexts or [])],
    }
    async with open_session() as session:
        await enqueue_outbox_event(
            session,
            event_key=f"chat.compliance:{run_id}:{target_message_id or 'final'}",
            routing_key=ROUTING_CHAT_COMPLIANCE_CHECK,
            payload=payload,
        )
        await session.commit()


async def handle_chat_compliance_check(
    message: EventMessage,
    *,
    review_strategy: ReviewStrategy | None = None,
) -> None:
    """消费 chat.compliance.check 事件并调用既有 StreamingComplianceMonitor 执行合规审核。"""
    payload = message.payload or {}
    reply_text = str(payload.get("reply_text") or "")
    if not reply_text.strip():
        return

    strategy: ReviewStrategy = review_strategy or ModelReviewStrategy()
    monitor = StreamingComplianceMonitor(
        review_strategy=strategy,
        user_query=str(payload.get("user_query") or ""),
        context=None,
        response_branch=str(payload.get("response_branch") or "normal"),
    )

    raw_history = payload.get("conversation_history")
    if isinstance(raw_history, list):
        monitor.conversation_history = [
            (str(item[0]), str(item[1]))
            for item in raw_history
            if isinstance(item, (list, tuple)) and len(item) >= 2
        ]

    raw_tools = payload.get("tool_contexts")
    if isinstance(raw_tools, list):
        for item in raw_tools:
            if isinstance(item, (list, tuple)) and len(item) >= 2:
                monitor.add_tool_context(str(item[0]), str(item[1]))

    target_message_id = str(payload.get("target_message_id") or f"msg_{payload.get('run_id', 'unknown')}")
    monitor.feed_answer(target_message_id, reply_text)

    verdict = await monitor.review_completed_turn()
    logger.info(
        "异步合规审核事件处理完成",
        event_key=message.event_key,
        run_id=payload.get("run_id"),
        thread_id=payload.get("thread_id"),
        passed=verdict.passed if verdict is not None else None,
    )
