import asyncio
from collections.abc import Iterator
from contextlib import contextmanager

from psycopg import AsyncConnection
from sqlalchemy import text
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import settings
from app.core.logging import get_logger

logger = get_logger(__name__)
_CHANNEL = "knowledge_ingestion_changed"


async def notify_ingestion_change(session: AsyncSession, user_id: int) -> None:
    """通知随事务提交送达，载荷仅用于路由到对应用户。"""
    await session.execute(
        text("SELECT pg_notify(:channel, :owner)"),
        {"channel": _CHANNEL, "owner": str(user_id)},
    )


class KnowledgeNotifications:
    """每个 API 进程用一条 PostgreSQL 连接监听，合并同一订阅的重复通知。"""

    def __init__(self) -> None:
        self._subscriptions: dict[int, set[asyncio.Event]] = {}

    @contextmanager
    def subscribe(self, user_id: int) -> Iterator[asyncio.Event]:
        pending = asyncio.Event()
        subscribers = self._subscriptions.setdefault(user_id, set())
        subscribers.add(pending)
        try:
            yield pending
        finally:
            subscribers.remove(pending)
            if not subscribers:
                del self._subscriptions[user_id]

    async def listen(self) -> None:
        while True:
            try:
                async with await AsyncConnection.connect(
                    settings.db.checkpoint_url, autocommit=True, connect_timeout=5,
                ) as connection:
                    await connection.execute(f"LISTEN {_CHANNEL}")
                    # 初次连上或重连后，现有订阅需要读取一次最新快照。
                    for subscribers in self._subscriptions.values():
                        for pending in subscribers:
                            pending.set()
                    async for notice in connection.notifies():
                        if notice.payload.isascii() and notice.payload.isdecimal() and len(notice.payload) <= 20:
                            for pending in self._subscriptions.get(int(notice.payload), ()):
                                pending.set()
            except Exception:
                logger.exception("知识库通知连接中断")
            await asyncio.sleep(2)
