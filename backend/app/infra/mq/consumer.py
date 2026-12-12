# 幂等事件分发器（IdempotentEventDispatcher）：基于 infra.consumed_events 复合主键与租约机制，
# 彻底消除消费者在执行中途 OOM/SIGKILL 崩溃后的永久跳过黑洞。

from __future__ import annotations

from collections.abc import Callable
from contextlib import AbstractAsyncContextManager
from datetime import datetime, timedelta, timezone

from sqlalchemy import and_, delete, update
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger
from app.infra.database import open_session

from .broker import EventHandler, EventMessage
from .models import ConsumedEvent

logger = get_logger(__name__)

SessionFactory = Callable[[], AbstractAsyncContextManager[AsyncSession]]


class IdempotentEventDispatcher:
    """包装业务事件处理器：使用 (consumer, event_key) 复合主键 + processing/completed 状态租约。

    - 首次消费：短事务原子插入 status='processing' 与 lease_until，随后无锁执行业务 handler。
    - 崩溃接管：若上一次处理在未完成前 OOM/SIGKILL，租约过期后（status='processing' AND lease_until <= now）
      允许新消费者原子接管并重新执行，避免永久丢消息。
    - 执行成功：短事务更新为 status='completed', lease_until=NULL，再由 Broker ACK；后续重复投递直接跳过。
    - 执行异常：删除 status='processing' 占位并向上抛异常，触发 Broker 阶梯重试。
    """

    def __init__(
        self,
        consumer_name: str,
        handler: EventHandler,
        *,
        session_factory: SessionFactory = open_session,
        lease_seconds: float = 300.0,
    ) -> None:
        self._consumer_name = consumer_name
        self._handler = handler
        self._session_factory = session_factory
        self._lease_seconds = max(1.0, float(lease_seconds))

    async def _try_claim(self, event_key: str, *, now: datetime | None = None) -> bool:
        current_time = now or datetime.now(timezone.utc)
        lease_until = current_time + timedelta(seconds=self._lease_seconds)
        async with self._session_factory() as session:
            base = pg_insert(ConsumedEvent).values(
                consumer=self._consumer_name,
                event_key=event_key,
                status="processing",
                lease_until=lease_until,
                processed_at=current_time,
            )
            stmt = (
                base.on_conflict_do_update(
                    index_elements=["consumer", "event_key"],
                    set_={
                        "status": "processing",
                        "lease_until": lease_until,
                        "processed_at": current_time,
                    },
                    where=and_(
                        ConsumedEvent.status == "processing",
                        ConsumedEvent.lease_until.is_not(None),
                        ConsumedEvent.lease_until <= current_time,
                    ),
                )
                .returning(ConsumedEvent.event_key)
            )
            claimed = await session.scalar(stmt)
            await session.commit()
            return claimed is not None

    async def _mark_completed(self, event_key: str, *, now: datetime | None = None) -> None:
        current_time = now or datetime.now(timezone.utc)
        async with self._session_factory() as session:
            stmt = (
                update(ConsumedEvent)
                .where(
                    ConsumedEvent.consumer == self._consumer_name,
                    ConsumedEvent.event_key == event_key,
                )
                .values(
                    status="completed",
                    lease_until=None,
                    processed_at=current_time,
                )
            )
            await session.execute(stmt)
            await session.commit()

    async def _release_claim(self, event_key: str) -> None:
        async with self._session_factory() as session:
            stmt = delete(ConsumedEvent).where(
                ConsumedEvent.consumer == self._consumer_name,
                ConsumedEvent.event_key == event_key,
                ConsumedEvent.status == "processing",
            )
            await session.execute(stmt)
            await session.commit()

    async def __call__(self, message: EventMessage, *, now: datetime | None = None) -> None:
        if not message.event_key:
            await self._handler(message)
            return

        claimed = await self._try_claim(message.event_key, now=now)
        if not claimed:
            logger.info(
                "跳过重复或正在处理中的事件（已幂等去重）",
                consumer=self._consumer_name,
                event_key=message.event_key,
                routing_key=message.routing_key,
            )
            return

        try:
            await self._handler(message)
            await self._mark_completed(message.event_key, now=now)
        except Exception:
            try:
                await self._release_claim(message.event_key)
            except Exception:
                logger.exception(
                    "释放失败事件的幂等占位失败",
                    consumer=self._consumer_name,
                    event_key=message.event_key,
                )
            raise
