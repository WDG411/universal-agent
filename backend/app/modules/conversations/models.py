# 业务会话表记录所有者、标题及最后活跃时间。会话 UUID 同时供运行引擎定位原有检查点。

import uuid

from sqlalchemy import BigInteger, String
from sqlalchemy.dialects.postgresql import UUID
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base, TimestampMixin


class ChatThread(TimestampMixin, Base):
    """会话元数据表 ORM 模型（user_id 逻辑外键关联 identity.users.id）。"""

    __tablename__ = "threads"
    __table_args__ = {"schema": "conversation"}

    # 会话主键 UUID，同时作为 LangGraph Checkpointer 的 thread_id
    id: Mapped[uuid.UUID] = mapped_column(
        UUID(as_uuid=True),
        primary_key=True,
        default=uuid.uuid4,
    )
    # 逻辑外键关联 identity.users.id，删除账号或会话时由应用层事务显式清理
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)
    # 侧边栏展示的会话标题，默认“新会话”
    title: Mapped[str] = mapped_column(String(200), nullable=False, default="新会话")
    # 标题来源状态：default（未命名默认） / auto（AI 已自动命名） / user（用户显式指定或重命名）
    title_source: Mapped[str] = mapped_column(String(20), nullable=False, default="default")
