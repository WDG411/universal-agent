# 使用 PostgreSQL LISTEN/NOTIFY 在入库事务和 SSE 订阅之间传递变更信号。客户端随后重新查询最新快照。

import asyncio
from collections.abc import Iterator
from contextlib import contextmanager

from sqlalchemy import text
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.pg_listener import PgListenLoop

_CHANNEL = "knowledge_ingestion_changed"  # 用户级文档列表通知。
INGESTION_QUEUE_CHANNEL = "knowledge_ingestion_queued"  # 可领任务产生时唤醒 Worker。


async def notify_ingestion_queued(session: AsyncSession) -> None:  # 在任务写入事务中登记唤醒信号。
    await session.execute(text("SELECT pg_notify(:channel, '')"), {"channel": INGESTION_QUEUE_CHANNEL})  # 事务提交才广播。


async def notify_ingestion_change(session: AsyncSession, user_id: int) -> None:
    """通知随事务提交送达，载荷仅用于路由到对应用户。"""
    await session.execute(
        text("SELECT pg_notify(:channel, :owner)"),
        {"channel": _CHANNEL, "owner": str(user_id)},
    )


class KnowledgeNotifications:  # 接收数据库通知并广播给用户范围内的订阅。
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

    def _wake_all(self) -> None:
        # 初次连上或重连后，现有订阅需要读取一次最新快照。
        for subscribers in self._subscriptions.values():
            for pending in subscribers:
                pending.set()

    def _handle_notify(self, _channel: str, payload: str) -> None:
        if payload.isascii() and payload.isdecimal() and len(payload) <= 20:
            for pending in self._subscriptions.get(int(payload), ()):
                pending.set()

    async def listen(self) -> None:
        """收到信号时只唤醒同一用户的订阅；连接失败后按指数退避重连并提示客户端补读。"""
        loop = PgListenLoop(
            _CHANNEL,
            self._handle_notify,
            on_connect=self._wake_all,
            label="knowledge_notifications",
        )
        await loop.run_forever()
