# 幂等事件分发器（IdempotentEventDispatcher）：基于 infra.consumed_events 防止重复消费产生二次副作用。

from __future__ import annotations

from collections.abc import Callable
from contextlib import AbstractAsyncContextManager

from sqlalchemy import delete
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger
from app.infra.database import open_session

from .broker import EventHandler, EventMessage
from .models import ConsumedEvent

logger = get_logger(__name__)

SessionFactory = Callable[[], AbstractAsyncContextManager[AsyncSession]]


class IdempotentEventDispatcher:
    """包装业务事件处理器：利用 INSERT ... ON CONFLICT DO NOTHING RETURNING event_key 实现精确一次语义。

    - 首次消费：原子插入 consumed_events 占位并提交短事务（外部 I/O 期间不持 DB 锁），随后执行 handler。
    - 重复投递：ON CONFLICT DO NOTHING 返回 None，直接跳过副作用并安全 ACK。
    - 消费异常：回滚删除 consumed_events 占位并向上抛出异常，让 Broker 按阶梯重试策略重新投递。
    """

    def __init__(
        self,
        consumer_name: str,
        handler: EventHandler,
        *,
        session_factory: SessionFactory = open_session,
    ) -> None:
        self._consumer_name = consumer_name
        self._handler = handler
        self._session_factory = session_factory

    async def _try_claim(self, event_key: str) -> bool:
        async with self._session_factory() as session:
            stmt = (
                pg_insert(ConsumedEvent)
                .values(event_key=event_key, consumer=self._consumer_name)
                .on_conflict_do_nothing(index_elements=["event_key"])
                .returning(ConsumedEvent.event_key)
            )
            claimed = await session.scalar(stmt)
            await session.commit()
            return claimed is not None

    async def _release_claim(self, event_key: str) -> None:
        async with self._session_factory() as session:
            await session.execute(delete(ConsumedEvent).where(ConsumedEvent.event_key == event_key))
            await session.commit()

    async def __call__(self, message: EventMessage) -> None:
        if not message.event_key:
            await self._handler(message)
            return

        claimed = await self._try_claim(message.event_key)
        if not claimed:
            logger.info(
                "跳过重复投递的事件（已幂等去重）",
                consumer=self._consumer_name,
                event_key=message.event_key,
                routing_key=message.routing_key,
            )
            return

        try:
            await self._handler(message)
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
