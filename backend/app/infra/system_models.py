# 系统治理 ORM 模型（位于 system Schema）：保存全局键值配置、系统公告、发信邮箱池与日维度运行指标。
# 下沉至 infra 层供 mail/analytics/system_settings 与 console 共用，保持 modules -> infra -> core 单向依赖。
# 全库遵循逻辑外键规范，不声明物理 ForeignKey 约束。

from datetime import date, datetime
from typing import Any
from uuid import UUID, uuid4

from sqlalchemy import BigInteger, Boolean, Date, DateTime, Integer, LargeBinary, String, Text, Uuid, func
from sqlalchemy.dialects.postgresql import JSONB
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base


class SystemSetting(Base):
    """全局系统治理配置表（system.settings）。"""

    __tablename__ = "settings"
    __table_args__ = {"schema": "system"}

    key: Mapped[str] = mapped_column(String(80), primary_key=True)
    value: Mapped[Any] = mapped_column(JSONB, nullable=False)
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())
    updated_by: Mapped[int | None] = mapped_column(BigInteger, nullable=True)


class SystemAnnouncement(Base):
    """全站系统公告表（system.announcements）。"""

    __tablename__ = "announcements"
    __table_args__ = {"schema": "system"}

    id: Mapped[UUID] = mapped_column(Uuid, primary_key=True, default=uuid4, server_default=func.gen_random_uuid())
    title: Mapped[str] = mapped_column(String(120), nullable=False)
    content: Mapped[str] = mapped_column(Text, nullable=False)
    level: Mapped[str] = mapped_column(String(16), nullable=False, default="info")
    published: Mapped[bool] = mapped_column(Boolean, nullable=False, default=False)
    created_by: Mapped[int | None] = mapped_column(BigInteger, nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class SystemMailAccount(Base):
    """发信邮箱池表（system.mail_accounts）：加密存储 SMTP 凭据，支持优先级轮询与故障切换。"""

    __tablename__ = "mail_accounts"
    __table_args__ = {"schema": "system"}

    id: Mapped[UUID] = mapped_column(Uuid, primary_key=True, default=uuid4, server_default=func.gen_random_uuid())
    name: Mapped[str] = mapped_column(String(80), nullable=False)
    smtp_host: Mapped[str] = mapped_column(String(255), nullable=False)
    smtp_port: Mapped[int] = mapped_column(Integer, nullable=False)
    use_tls: Mapped[bool] = mapped_column(Boolean, nullable=False, default=True)
    username: Mapped[str] = mapped_column(String(255), nullable=False)
    password_ciphertext: Mapped[bytes] = mapped_column(LargeBinary, nullable=False)
    from_email: Mapped[str] = mapped_column(String(255), nullable=False)
    from_name: Mapped[str] = mapped_column(String(120), nullable=False, default="Universal Agent")
    enabled: Mapped[bool] = mapped_column(Boolean, nullable=False, default=True)
    priority: Mapped[int] = mapped_column(Integer, nullable=False, default=100)
    last_used_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))
    last_error: Mapped[str | None] = mapped_column(String(500))
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class SystemDailyMetric(Base):
    """系统日维度运行指标持久化表（system.daily_metrics）：配合 Redis 实时计数沉淀长期趋势数据。"""

    __tablename__ = "daily_metrics"
    __table_args__ = {"schema": "system"}

    metric_date: Mapped[date] = mapped_column(Date, primary_key=True)
    active_users: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    new_users: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    chat_runs: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    chat_runs_completed: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    chat_runs_failed: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    documents_uploaded: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    mail_sent: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    mail_failed: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    api_requests: Mapped[int] = mapped_column(BigInteger, nullable=False, default=0)
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())
