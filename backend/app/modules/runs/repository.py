# 保存请求级执行尝试。一次发送与一次恢复分别拥有独立的 run_id，并记录所用图版本和终态。

from datetime import datetime, timedelta, timezone  # 读取或表示带时间信息的业务值。
from typing import Literal  # 引入 Literal，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from sqlalchemy import DateTime, ForeignKey, String, Text, func, update  # 引入供本文件共用的 DateTime、ForeignKey、String、Text。
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

from app.common.models import Base  # 引入 Base，供下文使用。
from app.core.logging import get_logger
from app.infra.database import open_session  # 打开独立的短生命周期会话。

logger = get_logger(__name__)

RunAttemptStatus = Literal["running", "completed", "interrupted", "cancelled", "error"]  # 设置RunAttemptStatus。


# 执行尝试与会话元数据通过外键关联。删除会话时，数据库自动清理该会话的执行尝试。
class RunAttempt(Base):  # 执行尝试与会话元数据通过外键关联。删除会话时，数据库自动清理该会话的执行尝试。
    """一次 POST SSE 执行的记录，恢复请求产生独立的尝试。"""

    __tablename__ = "run_attempts"  # 设置__tablename__。
    __table_args__ = {"schema": "conversation"}  # 设置__table_args__。

    id: Mapped[UUID] = mapped_column(primary_key=True)  # 为id映射 ORM 字段与数据库列。
    thread_id: Mapped[UUID] = mapped_column(ForeignKey("conversation.threads.id", ondelete="CASCADE"))  # 为会话 ID映射 ORM 字段与数据库列。
    graph_version: Mapped[str] = mapped_column(Text, nullable=False)  # 为执行图版本映射 ORM 字段与数据库列。
    operation: Mapped[str] = mapped_column(String(16), nullable=False)  # 为operation映射 ORM 字段与数据库列。
    status: Mapped[RunAttemptStatus] = mapped_column(String(16), nullable=False)  # 为当前状态映射 ORM 字段与数据库列。
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())  # 为created_at映射 ORM 字段与数据库列。
    finished_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 为finished_at映射 ORM 字段与数据库列。


class RunAttemptRepository:  # 创建运行尝试仓储。
    # 短事务记录尝试已经开始，模型调用和 SSE 发送期间无需保留这个业务会话。
    async def start(  # 短事务记录尝试已经开始，模型调用和 SSE 发送期间无需保留这个业务会话。
        self,  # 由 Python 传入当前实例。
        run_id: UUID,  # 传入执行尝试 ID。
        thread_id: UUID,  # 传入会话 ID。
        *,  # 后续参数只能按名称传入。
        graph_version: str,  # 传入执行图版本。
        operation: Literal["start", "resume"],  # 接收参数 operation，类型由签名约束。
    ) -> None:  # 使用固定值明确本项参数。
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            session.add(RunAttempt(  # 把当前对象纳入会话或集合。
                id=run_id, thread_id=thread_id,  # 为调用传入 id。
                graph_version=graph_version, operation=operation, status="running",  # 提供当前状态。
            ))  # 结束 RunAttempt 的参数列表。
            await session.commit()  # 等待提交事务并持久化操作完成。

    # 仅更新仍处于运行状态的记录，让重复收尾保持幂等并保留第一次写入的终态。
    async def finish(self, run_id: UUID, status: RunAttemptStatus) -> None:  # 仅更新仍处于运行状态的记录，让重复收尾保持幂等并保留第一次写入的终态。
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            await session.execute(  # 等待execute 的结果完成。
                update(RunAttempt)  # 使用update作为当前表达式的输入。
                .where(RunAttempt.id == run_id, RunAttempt.status == "running")  # 使用执行尝试 ID作为当前表达式的输入。
                .values(status=status, finished_at=func.now())  # 提供当前状态。
            )  # 结束 session.execute 的参数列表。
            await session.commit()  # 等待提交事务并持久化操作完成。

    async def recover_stale_running(self, *, older_than: timedelta = timedelta(minutes=30)) -> int:
        """将异常崩溃遗留的超时 running 尝试收尾为 error，避免僵尸状态长期滞留。"""
        cutoff = datetime.now(timezone.utc) - older_than
        async with open_session() as session:
            result = await session.execute(
                update(RunAttempt)
                .where(RunAttempt.status == "running", RunAttempt.created_at <= cutoff)
                .values(status="error", finished_at=func.now())
                .returning(RunAttempt.id)
            )
            recovered = len(result.all())
            await session.commit()
        if recovered:
            logger.info("已回收滞留运行尝试", count=recovered)
        return recovered
