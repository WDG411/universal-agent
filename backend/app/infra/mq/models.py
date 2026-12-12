# RabbitMQ 事务性发件箱与消费幂等去重 ORM 模型（位于 infra Schema）。
# 遵循全库逻辑外键规范，不声明物理 ForeignKey 约束。

from __future__ import annotations

from datetime import datetime
from typing import Any
from uuid import UUID, uuid4

from sqlalchemy import CheckConstraint, DateTime, Index, Integer, Text, Uuid, func, text
from sqlalchemy.dialects.postgresql import JSONB
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base


class OutboxEvent(Base):
    """事务性发件箱表（infra.outbox_events）：与业务写在同一事务提交，由 OutboxRelay 异步投递至 RabbitMQ。"""

    __tablename__ = "outbox_events"
    __table_args__ = (
        CheckConstraint("status IN ('pending', 'published', 'failed')", name="ck_outbox_events_status"),
        Index("idx_outbox_pending", "available_at", postgresql_where=text("status = 'pending'")),
        {"schema": "infra"},
    )

    id: Mapped[UUID] = mapped_column(Uuid, primary_key=True, default=uuid4, server_default=func.gen_random_uuid())
    event_key: Mapped[str] = mapped_column(Text, nullable=False, unique=True)
    routing_key: Mapped[str] = mapped_column(Text, nullable=False)
    payload: Mapped[dict[str, Any]] = mapped_column(JSONB, nullable=False)
    status: Mapped[str] = mapped_column(Text, nullable=False, default="pending", server_default="pending")
    attempts: Mapped[int] = mapped_column(Integer, nullable=False, default=0, server_default="0")
    last_error: Mapped[str | None] = mapped_column(Text, nullable=True)
    available_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), nullable=False, server_default=func.now())
    published_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), nullable=False, server_default=func.now())


class ConsumedEvent(Base):
    """事件消费幂等去重表（infra.consumed_events）：按 event_key 保证重复投递只产生一次业务副作用。"""

    __tablename__ = "consumed_events"
    __table_args__ = {"schema": "infra"}

    event_key: Mapped[str] = mapped_column(Text, primary_key=True)
    consumer: Mapped[str] = mapped_column(Text, nullable=False)
    processed_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), nullable=False, server_default=func.now())
