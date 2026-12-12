# 事务性发件箱写入辅助函数与 OutboxRelay 后台中继器（两阶段租约发布 + LISTEN/NOTIFY 即时唤醒 + 断连短路）。

from __future__ import annotations

import asyncio
from collections.abc import Callable
from contextlib import AbstractAsyncContextManager, suppress
from datetime import datetime, timedelta, timezone
from threading import Event as ThreadEvent
from typing import Any

from sqlalchemy import and_, or_, select, text, update
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.pg_listener import PgListenLoop

from .broker import EventBroker, EventMessage
from .models import OutboxEvent

logger = get_logger(__name__)

OUTBOX_NOTIFY_CHANNEL = "infra_outbox_ready"

SessionFactory = Callable[[], AbstractAsyncContextManager[AsyncSession]]

_CONNECTION_ERROR_CLASS_NAMES = frozenset({
    "AMQPConnectionError",
    "ChannelInvalidStateError",
    "ChannelClosed",
    "ConnectionClosed",
    "ProbableAuthenticationError",
    "StreamLostError",
})


def is_connection_level_error(exc: Exception) -> bool:
    """判断发布异常是否属于连接/信道级故障（命中时应立即短路本批剩余消息）。"""
    if isinstance(exc, (ConnectionError, TimeoutError, asyncio.TimeoutError, OSError)):
        return True
    for cls in type(exc).__mro__:
        if cls.__name__ in _CONNECTION_ERROR_CLASS_NAMES:
            return True
    return False


async def enqueue_outbox_event(
    session: AsyncSession,
    *,
    event_key: str,
    routing_key: str,
    payload: dict[str, Any],
) -> None:
    """在调用方当前数据库事务内幂等写入发件箱事件并发出 NOTIFY 唤醒信号（不提前 commit）。"""
    stmt = (
        pg_insert(OutboxEvent)
        .values(
            event_key=event_key,
            routing_key=routing_key,
            payload=payload,
        )
        .on_conflict_do_nothing(index_elements=["event_key"])
    )
    await session.execute(stmt)
    await session.execute(
        text("SELECT pg_notify(:channel, '')"),
        {"channel": OUTBOX_NOTIFY_CHANNEL},
    )


class OutboxRelay:
    """两阶段租约 Outbox 中继器：短事务认领 -> 无事务带超时发布（连接异常短路） -> 短事务回写，结合 PG NOTIFY 即时唤醒。"""

    def __init__(
        self,
        broker: EventBroker,
        *,
        session_factory: SessionFactory = open_session,
        poll_interval: float = 1.0,
        batch_size: int = 32,
        max_publish_attempts: int = 10,
        base_backoff_seconds: float = 2.0,
        max_backoff_seconds: float = 300.0,
        lease_seconds: float = 60.0,
        publish_timeout: float = 10.0,
        enable_pg_listen: bool = True,
        pg_listen_connect_fn: Any | None = None,
    ) -> None:
        self._broker = broker
        self._session_factory = session_factory
        self._poll_interval = poll_interval
        self._batch_size = batch_size
        self._max_publish_attempts = max_publish_attempts
        self._base_backoff_seconds = base_backoff_seconds
        self._max_backoff_seconds = max_backoff_seconds
        self._lease_seconds = max(5.0, float(lease_seconds))
        self._publish_timeout = max(0.5, float(publish_timeout))
        self._enable_pg_listen = enable_pg_listen
        self._pg_listen_connect_fn = pg_listen_connect_fn

    def _compute_backoff_seconds(self, attempts: int) -> float:
        exponent = max(0, attempts - 1)
        return min(self._base_backoff_seconds * (2**exponent), self._max_backoff_seconds)

    async def publish_once(self, *, now: datetime | None = None) -> int:
        """三阶段发布：短事务租约认领 -> 无事务逐条带超时发布（断连短路） -> 短事务回写。"""
        current_time = now or datetime.now(timezone.utc)
        lease_until = current_time + timedelta(seconds=self._lease_seconds)

        # 阶段 1：短事务 FOR UPDATE SKIP LOCKED 认领 pending 或租约已过期的 processing 记录
        claimed: list[tuple[Any, str, str, dict[str, Any], int]] = []
        async with self._session_factory() as session:
            stmt = (
                select(OutboxEvent)
                .where(
                    or_(
                        and_(
                            OutboxEvent.status == "pending",
                            OutboxEvent.available_at <= current_time,
                        ),
                        and_(
                            OutboxEvent.status == "processing",
                            OutboxEvent.locked_until.is_not(None),
                            OutboxEvent.locked_until <= current_time,
                        ),
                    )
                )
                .order_by(OutboxEvent.available_at.asc(), OutboxEvent.created_at.asc())
                .limit(self._batch_size)
                .with_for_update(skip_locked=True)
            )
            result = await session.scalars(stmt)
            events = list(result.all())
            if not events:
                return 0

            for event in events:
                event.status = "processing"
                event.locked_until = lease_until
                claimed.append((
                    event.id,
                    event.event_key,
                    event.routing_key,
                    event.payload,
                    int(event.attempts or 0),
                ))
            await session.commit()

        # 阶段 2：无数据库事务状态下逐条带超时发布；连接级异常立即短路并仅释放未发送条目租约
        succeeded_ids: list[Any] = []
        failed_updates: list[tuple[Any, int, str, str, datetime]] = []
        release_ids: list[Any] = []

        for idx, (event_id, event_key, routing_key, payload, prev_attempts) in enumerate(claimed):
            message = EventMessage(
                event_key=event_key,
                routing_key=routing_key,
                payload=payload,
            )
            try:
                await asyncio.wait_for(self._broker.publish(message), timeout=self._publish_timeout)
            except Exception as exc:
                attempts = prev_attempts + 1
                last_error = str(exc)[:1000]
                if attempts >= self._max_publish_attempts:
                    next_status = "failed"
                    next_available = current_time
                    logger.error(
                        "Outbox 事件发布重试耗尽，标记为 failed",
                        event_key=event_key,
                        routing_key=routing_key,
                        attempts=attempts,
                        error=last_error,
                    )
                else:
                    next_status = "pending"
                    delay = self._compute_backoff_seconds(attempts)
                    next_available = current_time + timedelta(seconds=delay)
                    logger.warning(
                        "Outbox 事件发布失败，已退避等待重试",
                        event_key=event_key,
                        routing_key=routing_key,
                        attempts=attempts,
                        backoff_seconds=delay,
                        error=last_error,
                    )
                failed_updates.append((event_id, attempts, next_status, last_error, next_available))

                if is_connection_level_error(exc):
                    remaining = claimed[idx + 1:]
                    if remaining:
                        release_ids.extend(item[0] for item in remaining)
                        logger.warning(
                            "检测到 Broker 连接级异常，短路本批剩余 Outbox 消息并释放租约",
                            short_circuited=len(remaining),
                            error_type=type(exc).__name__,
                        )
                    break
            else:
                succeeded_ids.append(event_id)

        # 阶段 3：短事务批量回写发布结果与租约释放
        async with self._session_factory() as session:
            if succeeded_ids:
                await session.execute(
                    update(OutboxEvent)
                    .where(OutboxEvent.id.in_(succeeded_ids))
                    .values(
                        status="published",
                        published_at=current_time,
                        locked_until=None,
                        last_error=None,
                    )
                )

            for event_id, attempts, next_status, last_error, next_available in failed_updates:
                await session.execute(
                    update(OutboxEvent)
                    .where(OutboxEvent.id == event_id)
                    .values(
                        status=next_status,
                        attempts=attempts,
                        last_error=last_error,
                        available_at=next_available,
                        locked_until=None,
                    )
                )

            if release_ids:
                await session.execute(
                    update(OutboxEvent)
                    .where(OutboxEvent.id.in_(release_ids))
                    .values(
                        status="pending",
                        locked_until=None,
                    )
                )

            await session.commit()

        return len(succeeded_ids)

    async def run_forever(self, stop_event: ThreadEvent | asyncio.Event) -> None:
        """结合 PostgreSQL LISTEN/NOTIFY 即时唤醒与定时兜底轮询持续中继发件箱直至收到停机信号。"""
        wake_event = asyncio.Event()
        listen_task: asyncio.Task[None] | None = None

        if self._enable_pg_listen:
            listen_loop = PgListenLoop(
                OUTBOX_NOTIFY_CHANNEL,
                on_notify=lambda _ch, _payload: wake_event.set(),
                on_connect=lambda: wake_event.set(),
                label="outbox_relay",
                connect_fn=self._pg_listen_connect_fn,
            )
            listen_task = asyncio.create_task(listen_loop.run_forever())

        try:
            while not stop_event.is_set():
                wake_event.clear()
                try:
                    published = await self.publish_once()
                    if published >= self._batch_size:
                        continue
                except asyncio.CancelledError:
                    raise
                except Exception:
                    logger.exception("OutboxRelay 本轮拉取或发布异常")

                if stop_event.is_set():
                    break
                try:
                    await asyncio.wait_for(wake_event.wait(), timeout=self._poll_interval)
                except asyncio.TimeoutError:
                    pass
        finally:
            if listen_task is not None:
                listen_task.cancel()
                with suppress(asyncio.CancelledError):
                    await listen_task
