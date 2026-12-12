# 对话回复后合规审核事件发布与消费者：解耦 chat.compliance.check 到独立 Worker 进程异步执行，
# 并在 Worker 内完成「还原 AgentRuntimeContext -> 模型合规审核 -> RunGate 写锁回写 Checkpointer -> ThreadEventBus 推送前端替换」闭环。

from __future__ import annotations

from collections.abc import Callable, Sequence
from contextlib import nullcontext
from typing import Any
from uuid import UUID

from langgraph.graph.state import CompiledStateGraph

from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.mq import EventHandler, EventMessage, ROUTING_CHAT_COMPLIANCE_CHECK, enqueue_outbox_event

from .concurrency import RunGate
from .engine.checkpoint_writer import persist_compliance_violation, persist_turn_approved
from .engine.compliance_monitor import StreamingComplianceMonitor
from .engine.model_strategies import ModelReviewStrategy
from .engine.state import AgentRuntimeContext, WorkflowModelDefaults
from .engine.strategies import ReviewStrategy
from .thread_events import ThreadEventBus

logger = get_logger(__name__)


def _serialize_conversation_history(
    conversation_history: Sequence[str | tuple[str, str] | list[str]] | None,
) -> list[str | list[str]]:
    serialized: list[str | list[str]] = []
    for item in conversation_history or ():
        if isinstance(item, str):
            if item.strip():
                serialized.append(item)
        elif isinstance(item, (list, tuple)) and len(item) >= 2:
            serialized.append([str(item[0]), str(item[1])])
    return serialized


def _deserialize_conversation_history(raw_history: Any) -> list[str]:
    if not isinstance(raw_history, list):
        return []
    lines: list[str] = []
    for item in raw_history:
        if isinstance(item, str):
            if item.strip():
                lines.append(item)
        elif isinstance(item, (list, tuple)) and len(item) >= 2:
            role = str(item[0]).strip()
            text = str(item[1]).strip()
            if text:
                lines.append(f"{role}：{text}" if role else text)
    return lines


async def enqueue_compliance_check_event(
    *,
    run_id: str,
    thread_id: str,
    user_id: int | None,
    user_query: str,
    reply_text: str,
    target_message_id: str,
    response_branch: str = "normal",
    conversation_history: Sequence[str | tuple[str, str] | list[str]] | None = None,
    tool_contexts: Sequence[tuple[str, str] | list[str]] | None = None,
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
        "conversation_history": _serialize_conversation_history(conversation_history),
        "tool_contexts": [
            [str(item[0]), str(item[1])]
            for item in (tool_contexts or ())
            if isinstance(item, (list, tuple)) and len(item) >= 2
        ],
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
    graph: CompiledStateGraph | None = None,
    gate: RunGate | None = None,
    thread_events: ThreadEventBus | None = None,
    model_defaults: Callable[[int], WorkflowModelDefaults] | None = None,
) -> None:
    """消费 chat.compliance.check 事件：还原用户上下文执行审核、加锁回写 Checkpointer 并推送违规通知。"""
    payload = message.payload or {}
    reply_text = str(payload.get("reply_text") or "")
    if not reply_text.strip():
        return

    raw_user_id = payload.get("user_id")
    user_id: int | None = None
    if raw_user_id is not None:
        try:
            user_id = int(raw_user_id)
        except (TypeError, ValueError):
            logger.warning("合规审核事件 user_id 非法，忽略用户上下文", raw_user_id=raw_user_id)

    context: AgentRuntimeContext | None = None
    if user_id is not None:
        resolved_defaults: WorkflowModelDefaults | None = None
        if model_defaults is not None:
            try:
                resolved_defaults = dict(model_defaults(user_id))
            except Exception:
                logger.warning("获取用户默认模型角色绑定失败，交由解析器回退", user_id=user_id, exc_info=True)
        context = AgentRuntimeContext(user_id=user_id, default_models=resolved_defaults)

    if review_strategy is None:
        from app.bootstrap import _resolve_agent_model
        from app.core.config import settings

        strategy: ReviewStrategy = ModelReviewStrategy(
            _resolve_agent_model,
            policy_dir=settings.review.policy_path,
        )
    else:
        strategy = review_strategy

    monitor = StreamingComplianceMonitor(
        review_strategy=strategy,
        user_query=str(payload.get("user_query") or ""),
        context=context,
        response_branch=str(payload.get("response_branch") or "normal"),
    )
    monitor.conversation_history = _deserialize_conversation_history(payload.get("conversation_history"))

    raw_tools = payload.get("tool_contexts")
    if isinstance(raw_tools, list):
        for item in raw_tools:
            if isinstance(item, (list, tuple)) and len(item) >= 2:
                monitor.add_tool_context(str(item[0]), str(item[1]))

    target_message_id = str(payload.get("target_message_id") or f"msg_{payload.get('run_id', 'unknown')}")
    monitor.feed_answer(target_message_id, reply_text)

    verdict = await monitor.review_completed_turn()
    if verdict is None:
        logger.info(
            "异步合规审核事件未产出结论，跳过回写",
            event_key=message.event_key,
            run_id=payload.get("run_id"),
            thread_id=payload.get("thread_id"),
        )
        return

    raw_thread_id = str(payload.get("thread_id") or "").strip()
    violation_payload: dict[str, Any] | None = None

    if graph is not None and raw_thread_id:
        thread_uuid = UUID(raw_thread_id)
        config: dict[str, Any] = {"configurable": {"thread_id": str(thread_uuid)}}
        if gate is not None:
            from .compliance_coordinator import make_run_gate_write_lock

            lock_cm = make_run_gate_write_lock(gate)(thread_uuid)
        else:
            lock_cm = nullcontext()

        async with lock_cm:
            if not verdict.passed:
                violation_payload = await persist_compliance_violation(
                    graph,
                    config,
                    verdict=verdict,
                    target_message_id=target_message_id,
                )
            else:
                await persist_turn_approved(
                    graph,
                    config,
                    comment=verdict.comment,
                    target_message_id=target_message_id or None,
                )

        if not verdict.passed and violation_payload is not None and thread_events is not None and user_id is not None:
            await thread_events.publish(
                user_id,
                "compliance_violation",
                {
                    "thread_id": str(thread_uuid),
                    "run_id": str(payload.get("run_id") or ""),
                    **violation_payload,
                },
            )

    logger.info(
        "异步合规审核事件处理完成",
        event_key=message.event_key,
        run_id=payload.get("run_id"),
        thread_id=raw_thread_id,
        user_id=user_id,
        passed=verdict.passed,
        persisted=graph is not None and bool(raw_thread_id),
    )


def make_chat_compliance_handler(
    *,
    review_strategy: ReviewStrategy,
    graph: CompiledStateGraph | None = None,
    gate: RunGate | None = None,
    thread_events: ThreadEventBus | None = None,
    model_defaults: Callable[[int], WorkflowModelDefaults] | None = None,
) -> EventHandler:
    """构造绑定真实合规策略、Checkpointer 图、RunGate 与 ThreadEventBus 的 MQ 消费者回调。"""

    async def _handler(message: EventMessage) -> None:
        await handle_chat_compliance_check(
            message,
            review_strategy=review_strategy,
            graph=graph,
            gate=gate,
            thread_events=thread_events,
            model_defaults=model_defaults,
        )

    return _handler
