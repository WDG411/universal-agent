# 定义知识库、文档和入库尝试。文档保存可用性，任务保存执行阶段、快照和错误。

import uuid  # 引入 uuid，供下文使用。
from datetime import datetime  # 读取或表示带时间信息的业务值。
from typing import Any, Literal  # 引入供本文件共用的 Any、Literal。

# 引入供本文件共用的 BigInteger、Boolean、DateTime、ForeignKey。
from sqlalchemy import BigInteger, Boolean, Computed, DateTime, ForeignKey, ForeignKeyConstraint, Identity, Integer, LargeBinary, String, Text, func
from sqlalchemy.dialects.postgresql import JSONB, UUID as PG_UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

from app.common.models import Base, TimestampMixin  # 引入供本文件共用的 Base、TimestampMixin。

ActiveIngestionStatus = Literal["queued", "parsing", "indexing"]  # 设置ActiveIngestionStatus。
IngestionStatus = Literal["queued", "parsing", "indexing", "succeeded", "failed"]  # 设置IngestionStatus。
ACTIVE_INGESTION_STATUSES = ("queued", "parsing", "indexing")  # 设置ACTIVE_INGESTION_STATUSES。


class KnowledgeBase(TimestampMixin, Base):  # 定义 KnowledgeBase 的数据结构与行为。
    """拥有一套有效检索配置和一个确定的 Milvus 向量模型。"""

    __tablename__ = "bases"  # 设置__tablename__。
    __table_args__ = (
        ForeignKeyConstraint(
            ("user_id", "embedding_model"),
            ("model_catalog.models.user_id", "model_catalog.models.id"),
            deferrable=True,
            initially="DEFERRED",
        ),
        ForeignKeyConstraint(
            ("user_id", "rerank_model"),
            ("model_catalog.models.user_id", "model_catalog.models.id"),
            deferrable=True,
            initially="DEFERRED",
        ),
        {"schema": "knowledge"},
    )

    id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), primary_key=True, default=uuid.uuid4)  # 为id映射 ORM 字段与数据库列。
    user_id: Mapped[int] = mapped_column(BigInteger, ForeignKey("identity.users.id", ondelete="CASCADE"))  # 为账户 ID映射 ORM 字段与数据库列。
    name: Mapped[str] = mapped_column(String(120))  # 为name映射 ORM 字段与数据库列。
    description: Mapped[str] = mapped_column(String(500), default="")  # 为可读约束说明映射 ORM 字段与数据库列。
    embedding_model: Mapped[str] = mapped_column(Text)  # 为索引向量模型映射 ORM 字段与数据库列。
    config: Mapped[dict[str, Any]] = mapped_column(JSONB)  # 为执行配置映射 ORM 字段与数据库列。
    rerank_model: Mapped[str | None] = mapped_column(
        Text, Computed("NULLIF(config->>'rerank_model', '')", persisted=True),
    )


class KnowledgeDocument(TimestampMixin, Base):  # 定义 KnowledgeDocument 的数据结构与行为。
    """原文件的长期业务记录。UUID 从上传到入库完成全程复用。"""

    __tablename__ = "documents"  # 设置__tablename__。
    __table_args__ = (  # 设置__table_args__。
        ForeignKeyConstraint(  # 使用ForeignKeyConstraint作为当前表达式的输入。
            ("kb_id", "user_id"), ("knowledge.bases.id", "knowledge.bases.user_id"), ondelete="CASCADE",  # 为调用传入 ondelete。
        ),  # 结束 ForeignKeyConstraint 的参数列表。
        {"schema": "knowledge"},  # 附加这行文字到当前模板或固定值。
    )  # 结束当前集合。

    id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True), primary_key=True, default=uuid.uuid4)  # 为id映射 ORM 字段与数据库列。
    kb_id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True))  # 为知识库 ID映射 ORM 字段与数据库列。
    user_id: Mapped[int] = mapped_column(BigInteger)  # 为账户 ID映射 ORM 字段与数据库列。
    file_name: Mapped[str] = mapped_column(String(255))  # 为用户原始文件名映射 ORM 字段与数据库列。
    file_type: Mapped[str] = mapped_column(String(30))  # 为file_type映射 ORM 字段与数据库列。
    size_bytes: Mapped[int] = mapped_column(BigInteger)  # 为size_bytes映射 ORM 字段与数据库列。
    storage_path: Mapped[str] = mapped_column(Text)  # 为存储路径映射 ORM 字段与数据库列。
    enabled: Mapped[bool] = mapped_column(Boolean, default=True)  # 为是否启用映射 ORM 字段与数据库列。
    status: Mapped[str] = mapped_column(String(30), default="uploaded")  # 为当前状态映射 ORM 字段与数据库列。
    parent_chunks: Mapped[int] = mapped_column(Integer, default=0)  # 为父块列表或数量映射 ORM 字段与数据库列。
    child_chunks: Mapped[int] = mapped_column(Integer, default=0)  # 为子块列表或数量映射 ORM 字段与数据库列。


class IngestionJob(Base):  # 定义 IngestionJob 的数据结构与行为。
    """一次确认入库或主动重试，分块参数和向量模型在入队时固定。"""

    __tablename__ = "ingestion_jobs"  # 设置__tablename__。
    __table_args__ = (
        ForeignKeyConstraint(
            ("doc_id", "user_id"),
            ("knowledge.documents.id", "knowledge.documents.user_id"),
            ondelete="CASCADE",
        ),
        ForeignKeyConstraint(
            ("user_id", "embedding_model"),
            ("model_catalog.models.user_id", "model_catalog.models.id"),
            deferrable=True,
            initially="DEFERRED",
        ),
        {"schema": "knowledge"},
    )

    id: Mapped[int] = mapped_column(BigInteger, Identity(always=True), primary_key=True)  # 为id映射 ORM 字段与数据库列。
    doc_id: Mapped[uuid.UUID] = mapped_column(PG_UUID(as_uuid=True))  # 为文档 ID映射 ORM 字段与数据库列。
    user_id: Mapped[int] = mapped_column(BigInteger)
    status: Mapped[IngestionStatus] = mapped_column(String(16), default="queued")  # 为当前状态映射 ORM 字段与数据库列。
    chunking: Mapped[dict[str, Any]] = mapped_column(JSONB)  # 为本次入库的分块策略映射 ORM 字段与数据库列。
    # 模型修改触发的索引任务沿用父块正文，跳过 OCR。
    reuse_parent_chunks: Mapped[bool] = mapped_column(Boolean, default=False)  # 为reuse_parent_chunks映射 ORM 字段与数据库列。
    embedding_model: Mapped[str] = mapped_column(Text)  # 为索引向量模型映射 ORM 字段与数据库列。
    catalog_id: Mapped[uuid.UUID | None] = mapped_column(PG_UUID(as_uuid=True))  # 目标索引代际。
    lease_token: Mapped[uuid.UUID | None] = mapped_column(PG_UUID(as_uuid=True))  # 每次领取的所有权凭证。
    lease_until: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 过期后允许其他 Worker 领取。
    error_message: Mapped[str | None] = mapped_column(String(1000))  # 为error_message映射 ORM 字段与数据库列。
    queued_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())  # 为queued_at映射 ORM 字段与数据库列。
    started_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 为started_at映射 ORM 字段与数据库列。
    finished_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 为finished_at映射 ORM 字段与数据库列。


class KnowledgeUserSettings(TimestampMixin, Base):
    """用户级知识库解析设置（个人 MinerU Token 密文）。"""

    __tablename__ = "user_settings"
    __table_args__ = {"schema": "knowledge"}

    user_id: Mapped[int] = mapped_column(
        BigInteger, ForeignKey("identity.users.id", ondelete="CASCADE"), primary_key=True,
    )
    mineru_token_ciphertext: Mapped[bytes | None] = mapped_column(LargeBinary, nullable=True)
