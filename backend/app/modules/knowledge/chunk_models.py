# 父块只保存文档引用、章节和正文。检索结果通过同一查询取得文档的文件名及知识库归属。

from datetime import datetime  # 读取或表示带时间信息的业务值。
import uuid  # 引入 uuid，供下文使用。

from sqlalchemy import ARRAY, DateTime, ForeignKey, Text, func  # 引入供本文件共用的 ARRAY、DateTime、ForeignKey、Text。
from sqlalchemy.dialects.postgresql import UUID as PG_UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

from app.common.models import Base  # 引入 Base，供下文使用。


class KnowledgeParentChunk(Base):  # 定义 KnowledgeParentChunk 的数据结构与行为。
    """Milvus 子块回表后读取的完整父块正文。"""

    __tablename__ = "parent_chunks"  # 设置__tablename__。
    __table_args__ = {"schema": "knowledge"}  # 设置__table_args__。

    id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), primary_key=True, default=uuid.uuid4)  # 为id映射 ORM 字段与数据库列。
    doc_id: Mapped[uuid.UUID] = mapped_column(ForeignKey("knowledge.documents.id", ondelete="CASCADE"))  # 为文档 ID映射 ORM 字段与数据库列。
    section_path: Mapped[list[str]] = mapped_column(ARRAY(Text), default=list)  # 为章节层级映射 ORM 字段与数据库列。
    content: Mapped[str] = mapped_column(Text)  # 为正文内容映射 ORM 字段与数据库列。
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())  # 为created_at映射 ORM 字段与数据库列。
