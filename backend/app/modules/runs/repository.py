# 保存请求级执行尝试。一次发送与一次恢复分别拥有独立的 run_id，并记录所用图版本和终态。

from datetime import datetime
from typing import Literal
from uuid import UUID

from sqlalchemy import CheckConstraint, DateTime, ForeignKey, Index, String, func, text, update
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base
from app.infra.database import engine, open_session

RunAttemptStatus = Literal["running", "completed", "interrupted", "cancelled", "error"]


# 执行尝试与会话元数据通过外键关联。删除会话时，数据库自动清理该会话的执行尝试。
class RunAttempt(Base):
    """一次 POST SSE 执行的记录，恢复请求产生独立的尝试。"""

    __tablename__ = "chat_run_attempts"
    __table_args__ = (
        CheckConstraint(
            "status IN ('running', 'completed', 'interrupted', 'cancelled', 'error')",
            name="chk_run_attempt_status",
        ),
        Index("idx_run_attempt_thread_started", "thread_id", "created_at"),
    )

    id: Mapped[UUID] = mapped_column(primary_key=True)
    thread_id: Mapped[UUID] = mapped_column(ForeignKey("chat_threads.id", ondelete="CASCADE"))
    agent_id: Mapped[str] = mapped_column(String, nullable=False)
    graph_version: Mapped[str] = mapped_column(String, nullable=False)
    operation: Mapped[str] = mapped_column(String(16), nullable=False)
    status: Mapped[RunAttemptStatus] = mapped_column(String(16), nullable=False)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    finished_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))


# 为已初始化的数据卷补建执行尝试表。事务级锁避免多个应用实例同时创建表。
async def ensure_run_schema() -> None:
    async with engine.begin() as connection:
        await connection.execute(text("SELECT pg_advisory_xact_lock(46391203)"))
        await connection.run_sync(RunAttempt.__table__.create, checkfirst=True)


class RunAttemptRepository:
    # 短事务记录尝试已经开始，模型调用和 SSE 发送期间无需保留这个业务会话。
    async def start(
        self,
        run_id: UUID,
        thread_id: UUID,
        *,
        agent_id: str,
        graph_version: str,
        operation: Literal["start", "resume"],
    ) -> None:
        async with open_session() as session:
            session.add(RunAttempt(
                id=run_id, thread_id=thread_id, agent_id=agent_id,
                graph_version=graph_version, operation=operation, status="running",
            ))
            await session.commit()

    # 仅更新仍处于运行状态的记录，让重复收尾保持幂等并保留第一次写入的终态。
    async def finish(self, run_id: UUID, status: RunAttemptStatus) -> None:
        async with open_session() as session:
            await session.execute(
                update(RunAttempt)
                .where(RunAttempt.id == run_id, RunAttempt.status == "running")
                .values(status=status, finished_at=func.now())
            )
            await session.commit()
