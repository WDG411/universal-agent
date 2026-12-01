# 知识库和文档的业务模型。库级配置、原文件位置与文档工作状态保存于 PostgreSQL，父块正文由独立模型管理。

from typing import Any
import uuid

from sqlalchemy import BigInteger, Boolean, ForeignKey, Integer, String, Text
from sqlalchemy.dialects.postgresql import JSONB, UUID as PG_UUID
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base, TimestampMixin


# 按所有者管理知识集合、默认检索策略和实际索引模型。
class KnowledgeBase(TimestampMixin, Base):
    """用户知识库集合元数据（映射 biz.knowledge_bases）"""

    __tablename__ = "knowledge_bases"

    id: Mapped[uuid.UUID] = mapped_column(
        PG_UUID(as_uuid=True),
        primary_key=True,
        default=uuid.uuid4,
    )
    user_id: Mapped[int] = mapped_column(
        BigInteger,
        ForeignKey("users.id", ondelete="CASCADE"),
        nullable=False,
    )
    name: Mapped[str] = mapped_column(String(120), nullable=False)
    description: Mapped[str] = mapped_column(String(500), nullable=False, default="")
    config: Mapped[dict[str, Any]] = mapped_column(JSONB, nullable=False, default=dict)


# 同一文档 ID 从上传、待确认到索引可检索全程复用。入库快照仅在用户确认后写入。
class KnowledgeDocument(TimestampMixin, Base):
    """知识库文档元数据与索引状态（映射 biz.knowledge_documents）"""

    __tablename__ = "knowledge_documents"

    id: Mapped[uuid.UUID] = mapped_column(
        PG_UUID(as_uuid=True),
        primary_key=True,
        default=uuid.uuid4,
    )
    kb_id: Mapped[uuid.UUID] = mapped_column(
        PG_UUID(as_uuid=True),
        ForeignKey("knowledge_bases.id", ondelete="CASCADE"),
        nullable=False,
    )
    user_id: Mapped[int] = mapped_column(
        BigInteger,
        ForeignKey("users.id", ondelete="CASCADE"),
        nullable=False,
    )
    file_name: Mapped[str] = mapped_column(String(255), nullable=False)
    file_type: Mapped[str] = mapped_column(String(30), nullable=False)
    size_bytes: Mapped[int] = mapped_column(BigInteger, nullable=False)
    storage_path: Mapped[str] = mapped_column(Text, nullable=False)
    enabled: Mapped[bool] = mapped_column(Boolean, nullable=False, default=True)
    status: Mapped[str] = mapped_column(String(30), nullable=False, default="uploaded")
    error_message: Mapped[str | None] = mapped_column(Text, nullable=True)
    parent_chunks: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    child_chunks: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    # 冻结已经确认的分块与向量配置，解析失败后重试时继续使用。
    ingest_config: Mapped[dict[str, Any] | None] = mapped_column(JSONB)
    # processing 的细分阶段，用于区分排队、解析和索引。
    ingest_stage: Mapped[str | None] = mapped_column(String(20))
