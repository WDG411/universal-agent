# 业务会话表记录所有者、标题及最后活跃时间。会话 UUID 同时供运行引擎定位原有检查点。

# 导入 uuid 生成全局唯一会话 ID
import uuid

# 导入 SQLAlchemy 大整型、外键与字符串列类型
from sqlalchemy import BigInteger, ForeignKey, String
# 导入 PostgreSQL 原生 UUID 列类型
from sqlalchemy.dialects.postgresql import UUID
# 导入 ORM 强类型字段标注与列定义
from sqlalchemy.orm import Mapped, mapped_column

# 导入业务表基类（归属 biz Schema）与时间戳混入类
from app.common.models import Base, TimestampMixin


class ChatThread(TimestampMixin, Base):
    """会话元数据表 ORM 模型（映射 biz.chat_threads）"""

    # 指定表名，结合 Base.metadata 落在 biz.chat_threads
    __tablename__ = "chat_threads"

    # 会话主键 UUID，同时作为 LangGraph Checkpointer 的 thread_id
    id: Mapped[uuid.UUID] = mapped_column(
        UUID(as_uuid=True),
        primary_key=True,
        default=uuid.uuid4,
    )
    # 会话归属用户外键（同 Schema 下引用 biz.users.id，用户删除时级联删除会话）
    user_id: Mapped[int] = mapped_column(
        BigInteger,
        ForeignKey("users.id", ondelete="CASCADE"),
        nullable=False,
    )
    # 侧边栏展示的会话标题，默认“新会话”
    title: Mapped[str] = mapped_column(String(200), nullable=False, default="新会话")
    # 标题来源状态：default（未命名默认） / auto（AI 已自动命名） / user（用户显式指定或重命名）
    title_source: Mapped[str] = mapped_column(String(20), nullable=False, default="default")
