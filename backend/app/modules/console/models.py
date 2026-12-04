# 系统治理 ORM 模型（位于 system Schema）：保存全局键值配置与后续系统公告。

from datetime import datetime
from typing import Any

from sqlalchemy import DateTime, ForeignKey, String, func
from sqlalchemy.dialects.postgresql import JSONB
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base


class SystemSetting(Base):
    """全局系统治理配置表（system.settings）。"""

    __tablename__ = "settings"
    __table_args__ = {"schema": "system"}

    key: Mapped[str] = mapped_column(String(80), primary_key=True)
    value: Mapped[Any] = mapped_column(JSONB, nullable=False)
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    updated_by: Mapped[int | None] = mapped_column(ForeignKey("identity.users.id", ondelete="SET NULL"))
