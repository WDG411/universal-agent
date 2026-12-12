# 知识库入库事件消费者：响应 RabbitMQ knowledge.ingest.requested 并唤醒/驱动入库处理器。

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable

from app.core.logging import get_logger
from app.infra.mq import EventHandler, EventMessage

logger = get_logger(__name__)


def make_knowledge_ingest_handler(
    *,
    wake: asyncio.Event | None = None,
    process_next: Callable[[], Awaitable[bool]] | None = None,
) -> EventHandler:
    """构造 knowledge.ingest.requested 幂等事件处理器。

    - 在独立 Worker 进程中：置位共享 wake 事件，立即唤醒入库消费槽领取待处理任务。
    - 在显式传入 process_next 的测试/同步驱动场景：直接触发一次任务领取执行。
    """

    async def _handle(message: EventMessage) -> None:
        payload = message.payload or {}
        logger.info(
            "收到知识库入库事件",
            event_key=message.event_key,
            doc_id=payload.get("doc_id"),
            job_id=payload.get("job_id"),
            stage=payload.get("stage"),
        )
        if wake is not None:
            wake.set()
        if process_next is not None:
            await process_next()

    return _handle
