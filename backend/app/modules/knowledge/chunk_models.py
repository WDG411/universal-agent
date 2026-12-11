# 父块只保存文档引用、确定性序号、章节和正文。检索结果通过同一查询取得文档的文件名及知识库归属。

from datetime import datetime
import uuid

from sqlalchemy import ARRAY, DateTime, Integer, Text, func
from sqlalchemy.dialects.postgresql import UUID as PG_UUID
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base


class KnowledgeParentChunk(Base):
    """Milvus 子块回表后读取的完整父块正文（doc_id 逻辑外键关联 knowledge.documents.id）。"""

    __tablename__ = "parent_chunks"
    __table_args__ = {"schema": "knowledge"}

    id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), primary_key=True, default=uuid.uuid4)
    doc_id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), nullable=False)
    chunk_index: Mapped[int] = mapped_column(Integer, nullable=False, default=0, server_default="0")
    section_path: Mapped[list[str]] = mapped_column(ARRAY(Text), default=list)
    content: Mapped[str] = mapped_column(Text)
    char_count: Mapped[int] = mapped_column(Integer, nullable=False, default=0, server_default="0")
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
