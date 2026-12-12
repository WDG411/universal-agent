# 事务性发件箱写入辅助函数与 OutboxRelay 后台中继器（FOR UPDATE SKIP LOCKED + 指数退避）。

from __future__ import annotations

import asyncio
from collections.abc import Callable
from contextlib import AbstractAsyncContextManager
from datetime import datetime, timedelta, timezone
from threading import Event as ThreadEvent
from typing import Any

from sqlalchemy import select
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger
from app.infra.database import open_session

from .broker import EventBroker, EventMessage
from .models import OutboxEvent

logger = get_logger(__name__)

SessionFactory = Callable[[], AbstractAsyncContextManager[AsyncSession]]


async def enqueue_outbox_event(
    session: AsyncSession,
    *,
    event_key: str,
    routing_key: str,
    payload: dict[str, Any],
) -> None:
    """在调用方当前数据库事务内幂等写入发件箱事件（基于 event_key 去重，不提前 commit）。"""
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


class OutboxRelay:
    """定时拉取 infra.outbox_events 中待发布事件并通过 EventBroker 可靠投递。"""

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
    ) -> None:
        self._broker = broker
        self._session_factory = session_factory
        self._poll_interval = poll_interval
        self._batch_size = batch_size
        self._max_publish_attempts = max_publish_attempts
        self._base_backoff_seconds = base_backoff_seconds
        self._max_backoff_seconds = max_backoff_seconds

    def _compute_backoff_seconds(self, attempts: int) -> float:
        exponent = max(0, attempts - 1)
        return min(self._base_backoff_seconds * (2**exponent), self._max_backoff_seconds)

    async def publish_once(self, *, now: datetime | None = None) -> int:
        """拉取一批到期 pending 事件（FOR UPDATE SKIP LOCKED），投递并更新状态；返回已发布条数。"""
        current_time = now or datetime.now(timezone.utc)
        published_count = 0

        async with self._session_factory() as session:
            stmt = (
                select(OutboxEvent)
                .where(
                    OutboxEvent.status == "pending",
                    OutboxEvent.available_at <= current_time,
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
                message = EventMessage(
                    event_key=event.event_key,
                    routing_key=event.routing_key,
                    payload=event.payload,
                )
                try:
                    await self._broker.publish(message)
                except Exception as exc:
                    event.attempts = (event.attempts or 0) + 1
                    event.last_error = str(exc)[:1000]
                    if event.attempts >= self._max_publish_attempts:
                        event.status = "failed"
                        logger.error(
                            "Outbox 事件发布重试耗尽，标记为 failed",
                            event_key=event.event_key,
                            routing_key=event.routing_key,
                            attempts=event.attempts,
                            error=event.last_error,
                        )
                    else:
                        delay = self._compute_backoff_seconds(event.attempts)
                        event.available_at = current_time + timedelta(seconds=delay)
                        logger.warning(
                            "Outbox 事件发布失败，已退避等待重试",
                            event_key=event.event_key,
                            routing_key=event.routing_key,
                            attempts=event.attempts,
                            backoff_seconds=delay,
                            error=event.last_error,
                        )
                else:
                    event.status = "published"
                    event.published_at = current_time
                    event.last_error = None
                    published_count += 1

            await session.commit()

        return published_count

    async def run_forever(self, stop_event: ThreadEvent | asyncio.Event) -> None:
        """持续轮询发件箱直至收到停机信号。"""
        while not stop_event.is_set():
            try:
                published = await self.publish_once()
                if published >= self._batch_size:
                    continue
            except asyncio.CancelledError:
                raise
            except Exception:
                logger.exception("OutboxRelay 本轮拉取或发布异常")
            await asyncio.sleep(self._poll_interval)
