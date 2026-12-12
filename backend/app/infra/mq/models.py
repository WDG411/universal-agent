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
        CheckConstraint(
            "status IN ('pending', 'processing', 'published', 'failed')",
            name="ck_outbox_events_status",
        ),
        Index("idx_outbox_pending", "available_at", postgresql_where=text("status = 'pending'")),
        Index("idx_outbox_published_at", "published_at", postgresql_where=text("status = 'published'")),
        Index("idx_outbox_processing_lease", "locked_until", postgresql_where=text("status = 'processing'")),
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
    locked_until: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    published_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), nullable=False, server_default=func.now())


class ConsumedEvent(Base):
    """事件消费幂等去重表（infra.consumed_events）：按 (consumer, event_key) 复合主键与租约保障至少一次投递下的精确一次副作用。"""

    __tablename__ = "consumed_events"
    __table_args__ = (
        CheckConstraint("status IN ('processing', 'completed')", name="ck_consumed_events_status"),
        Index("idx_consumed_processed_at", "processed_at"),
        {"schema": "infra"},
    )

    consumer: Mapped[str] = mapped_column(Text, primary_key=True)
    event_key: Mapped[str] = mapped_column(Text, primary_key=True)
    status: Mapped[str] = mapped_column(Text, nullable=False, default="completed", server_default="completed")
    lease_until: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    processed_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), nullable=False, server_default=func.now())
