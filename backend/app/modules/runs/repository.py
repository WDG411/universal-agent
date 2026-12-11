# 保存请求级执行尝试。一次发送与一次恢复分别拥有独立的 run_id，并记录所用图版本、归属用户和终态。

from collections.abc import Awaitable, Callable
from datetime import datetime, timedelta, timezone
from typing import Literal
from uuid import UUID

from sqlalchemy import BigInteger, DateTime, String, Text, Uuid, func, select, update
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base
from app.core.logging import get_logger
from app.infra.analytics import record_metric
from app.infra.database import open_session

logger = get_logger(__name__)

RunAttemptStatus = Literal["running", "completed", "interrupted", "cancelled", "error"]


class RunAttempt(Base):
    """一次 POST SSE 执行的记录，恢复请求产生独立的尝试（thread_id 逻辑外键关联 conversation.threads.id）。"""

    __tablename__ = "run_attempts"
    __table_args__ = {"schema": "conversation"}

    id: Mapped[UUID] = mapped_column(Uuid, primary_key=True)
    thread_id: Mapped[UUID] = mapped_column(Uuid, nullable=False)
    user_id: Mapped[int | None] = mapped_column(BigInteger, nullable=True)
    graph_version: Mapped[str] = mapped_column(Text, nullable=False)
    operation: Mapped[str] = mapped_column(String(16), nullable=False)
    status: Mapped[RunAttemptStatus] = mapped_column(String(16), nullable=False)
    error_code: Mapped[str | None] = mapped_column(String(64), nullable=True)
    error_message: Mapped[str | None] = mapped_column(String(1000), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    finished_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))


class RunAttemptRepository:
    # 短事务记录尝试已经开始，模型调用和 SSE 发送期间无需保留业务会话。
    async def start(
        self,
        run_id: UUID,
        thread_id: UUID,
        *,
        graph_version: str,
        operation: Literal["start", "resume"],
        user_id: int | None = None,
    ) -> None:
        async with open_session() as session:
            session.add(RunAttempt(
                id=run_id,
                thread_id=thread_id,
                user_id=user_id,
                graph_version=graph_version,
                operation=operation,
                status="running",
            ))
            await session.commit()
        await record_metric("chat_runs")

    # 仅更新仍处于运行状态的记录，让重复收尾保持幂等并保留第一次写入的终态。
    async def finish(
        self,
        run_id: UUID,
        status: RunAttemptStatus,
        *,
        error_code: str | None = None,
        error_message: str | None = None,
    ) -> None:
        values: dict[str, object] = {"status": status, "finished_at": func.now()}
        if status == "error":
            if error_code:
                values["error_code"] = error_code[:64]
            if error_message:
                values["error_message"] = error_message[:1000]
        async with open_session() as session:
            result = await session.execute(
                update(RunAttempt)
                .where(RunAttempt.id == run_id, RunAttempt.status == "running")
                .values(**values)
                .returning(RunAttempt.id)
            )
            updated = result.first() is not None
            await session.commit()
        if updated:
            if status == "completed":
                await record_metric("chat_runs_completed")
            elif status == "error":
                await record_metric("chat_runs_failed")

    async def recover_stale_running(
        self,
        *,
        older_than: timedelta = timedelta(minutes=30),
        is_thread_active: Callable[[UUID], Awaitable[bool]] | None = None,
    ) -> int:
        """仅回收已失联（不再持有活跃执行锁）的超时 running 尝试，避免误伤长对话。"""
        cutoff = datetime.now(timezone.utc) - older_than
        stale_values = {
            "status": "error",
            "error_code": "STALE_RUN_RECOVERED",
            "error_message": "执行进程异常中断，已由后台巡检回收",
            "finished_at": func.now(),
        }
        if is_thread_active is None:
            async with open_session() as session:
                result = await session.execute(
                    update(RunAttempt)
                    .where(RunAttempt.status == "running", RunAttempt.created_at <= cutoff)
                    .values(**stale_values)
                    .returning(RunAttempt.id)
                )
                recovered = len(result.all())
                await session.commit()
        else:
            async with open_session() as session:
                rows = (
                    await session.execute(
                        select(RunAttempt.id, RunAttempt.thread_id).where(
                            RunAttempt.status == "running",
                            RunAttempt.created_at <= cutoff,
                        )
                    )
                ).all()

            stale_ids: list[UUID] = []
            for attempt_id, thread_id in rows:
                if await is_thread_active(thread_id):
                    continue
                stale_ids.append(attempt_id)

            if not stale_ids:
                return 0

            async with open_session() as session:
                result = await session.execute(
                    update(RunAttempt)
                    .where(RunAttempt.id.in_(stale_ids), RunAttempt.status == "running")
                    .values(**stale_values)
                    .returning(RunAttempt.id)
                )
                recovered = len(result.all())
                await session.commit()
        if recovered:
            logger.info("已回收失联滞留运行尝试", count=recovered)
        return recovered
