# 定义知识库、文档和入库尝试。文档保存可用性，任务保存执行阶段、快照和错误。
# 全库遵循逻辑外键规范，不声明物理 ForeignKey / ForeignKeyConstraint，级联清理在仓储事务中显式完成。

import uuid
from datetime import datetime
from typing import Any, Literal

from sqlalchemy import BigInteger, Boolean, CHAR, Computed, DateTime, Identity, Integer, LargeBinary, String, Text, func
from sqlalchemy.dialects.postgresql import JSONB, UUID as PG_UUID
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base, TimestampMixin

ActiveIngestionStatus = Literal["queued", "parsing", "indexing"]
IngestionStatus = Literal["queued", "parsing", "indexing", "succeeded", "failed"]
ACTIVE_INGESTION_STATUSES = ("queued", "parsing", "indexing")


class KnowledgeBase(TimestampMixin, Base):
    """文档集合容器，保存可选的默认分块与检索偏好；具体索引向量模型按文档独立记录。"""

    __tablename__ = "bases"
    __table_args__ = {"schema": "knowledge"}

    id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), primary_key=True, default=uuid.uuid4)
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)  # 逻辑外键 -> identity.users.id
    name: Mapped[str] = mapped_column(String(120))
    description: Mapped[str] = mapped_column(String(500), default="")
    # 可选的默认向量模型偏好（逻辑外键 -> model_catalog.models.id），留空时入库按文档或全局默认职责选取。
    embedding_model: Mapped[str] = mapped_column(Text, default="", server_default="")
    config: Mapped[dict[str, Any]] = mapped_column(JSONB)
    rerank_model: Mapped[str | None] = mapped_column(
        Text, Computed("NULLIF(config->>'rerank_model', '')", persisted=True),
    )


class KnowledgeDocument(TimestampMixin, Base):
    """原文件的长期业务记录。UUID 从上传到入库完成全程复用。"""

    __tablename__ = "documents"
    __table_args__ = {"schema": "knowledge"}

    id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), primary_key=True, default=uuid.uuid4)
    kb_id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), nullable=False)  # 逻辑外键 -> knowledge.bases.id
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)  # 逻辑外键 -> identity.users.id
    file_name: Mapped[str] = mapped_column(String(255))
    file_type: Mapped[str] = mapped_column(String(30))
    mime_type: Mapped[str | None] = mapped_column(String(120), nullable=True)
    size_bytes: Mapped[int] = mapped_column(BigInteger)
    content_sha256: Mapped[str | None] = mapped_column(CHAR(64), nullable=True)
    storage_path: Mapped[str] = mapped_column(Text)
    enabled: Mapped[bool] = mapped_column(Boolean, default=True)
    status: Mapped[str] = mapped_column(String(30), default="uploaded")
    parent_chunks: Mapped[int] = mapped_column(Integer, default=0)
    child_chunks: Mapped[int] = mapped_column(Integer, default=0)


class IngestionJob(Base):
    """一次确认入库或主动重试，分块参数和向量模型在入队时固定并独立归属于该文档。"""

    __tablename__ = "ingestion_jobs"
    __table_args__ = {"schema": "knowledge"}

    id: Mapped[int] = mapped_column(BigInteger, Identity(always=True), primary_key=True)
    doc_id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), nullable=False)  # 逻辑外键 -> knowledge.documents.id
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)  # 逻辑外键 -> identity.users.id
    status: Mapped[IngestionStatus] = mapped_column(String(16), default="queued")
    chunking: Mapped[dict[str, Any]] = mapped_column(JSONB)
    # 模型修改触发的索引任务沿用父块正文，跳过 OCR。
    reuse_parent_chunks: Mapped[bool] = mapped_column(Boolean, default=False)
    embedding_model: Mapped[str] = mapped_column(Text)  # 逻辑外键 -> model_catalog.models.id
    catalog_id: Mapped[uuid.UUID | None] = mapped_column(PG_UUID(as_uuid=True))  # 目标索引代际。
    lease_token: Mapped[uuid.UUID | None] = mapped_column(PG_UUID(as_uuid=True))  # 每次领取的所有权凭证。
    lease_until: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 过期后允许其他 Worker 领取。
    error_message: Mapped[str | None] = mapped_column(String(1000))
    queued_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    started_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))
    finished_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))


class KnowledgeUserSettings(TimestampMixin, Base):
    """用户级知识库解析设置（个人 MinerU Token 密文）。"""

    __tablename__ = "user_settings"
    __table_args__ = {"schema": "knowledge"}

    user_id: Mapped[int] = mapped_column(BigInteger, primary_key=True)  # 逻辑外键 -> identity.users.id
    mineru_token_ciphertext: Mapped[bytes | None] = mapped_column(LargeBinary, nullable=True)
