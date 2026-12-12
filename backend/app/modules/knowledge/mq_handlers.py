# 知识库入库事件消费者：响应 RabbitMQ knowledge.ingest.requested 并唤醒/驱动入库处理器。

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable

from app.core.logging import get_logger
from app.infra.mq import EventHandler, EventMessage

logger = get_logger(__name__)


def _extract_job_ids(payload: dict[str, object]) -> list[int]:
    """从单任务 job_id 或批量重建 job_ids 中提取去重后的整型任务 ID 列表。"""
    ids: list[int] = []
    seen: set[int] = set()

    raw_single = payload.get("job_id")
    if isinstance(raw_single, int) and not isinstance(raw_single, bool):
        seen.add(raw_single)
        ids.append(raw_single)

    raw_batch = payload.get("job_ids")
    if isinstance(raw_batch, list):
        for item in raw_batch:
            if isinstance(item, int) and not isinstance(item, bool) and item not in seen:
                seen.add(item)
                ids.append(item)
    return ids


def make_knowledge_ingest_handler(
    *,
    wake: asyncio.Event | None = None,
    process_next: Callable[[], Awaitable[bool]] | None = None,
    process_job: Callable[[int], Awaitable[bool]] | None = None,
) -> EventHandler:
    """构造 knowledge.ingest.requested 幂等事件处理器。

    - 在独立 Worker 进程中：置位共享 wake 事件，立即唤醒入库消费槽领取待处理任务。
    - 显式传入 process_job 时：按 payload 中的 job_id / job_ids 精准触发对应入库任务。
    - 显式传入 process_next 时：按任务数触发领取执行（无待处理任务即提前停止）。
    """

    async def _handle(message: EventMessage) -> None:
        payload = message.payload or {}
        stage = payload.get("stage")
        job_ids = _extract_job_ids(payload)

        if stage == "uploaded":
            logger.debug(
                "忽略仅上传阶段的无效知识库入库事件",
                event_key=message.event_key,
                kb_id=payload.get("kb_id"),
                doc_id=payload.get("doc_id"),
            )
            return

        logger.info(
            "收到知识库入库事件",
            event_key=message.event_key,
            kb_id=payload.get("kb_id"),
            doc_id=payload.get("doc_id"),
            job_id=payload.get("job_id"),
            job_ids=job_ids,
            stage=stage,
        )
        if wake is not None:
            wake.set()
        if process_job is not None and job_ids:
            for jid in job_ids:
                await process_job(jid)
            return
        if process_next is not None:
            target_runs = max(1, len(job_ids))
            for _ in range(target_runs):
                if not await process_next():
                    break

    return _handle
