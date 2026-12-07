# 定义知识库配置、文档状态、入库命令和召回响应。字段与前端协议的 snake_case 约定一致。

from datetime import datetime
from typing import Annotated, Literal
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field, StringConstraints

from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkOverlap, ChunkSize, ChunkStrategy
from app.modules.knowledge.retrieval.query_expansion import QueryStrategy

DocumentIndexStatus = Literal["uploaded", "processing", "ready", "failed"]


class KnowledgeRetrievalConfig(ChunkingConfig):
    """知识库默认分块与混合检索配置（向量模型为可选默认偏好，实际索引按文档独立记录）。"""

    model_config = ConfigDict(extra="ignore")

    chunk_strategy: ChunkStrategy = "parent_child_markdown"
    child_chunk_size: ChunkSize = 500
    child_chunk_overlap: ChunkOverlap = 50
    embedding_model: str = Field(default="")
    hybrid_bm25: bool = True
    rerank_enabled: bool = True
    rerank_model: str = Field(default="")
    top_k: int = Field(default=4, ge=1, le=20)
    query_strategy: QueryStrategy = "single"

    def chunking(self) -> ChunkingConfig:
        return ChunkingConfig.model_validate(self.model_dump(include=set(ChunkingConfig.model_fields)))


class KnowledgeDocumentItem(BaseModel):
    """文档列表单项视图（包含该文档入库时实际绑定的向量模型）。"""

    doc_id: UUID
    name: str
    size_bytes: int
    file_type: str
    parent_chunks: int
    child_chunks: int
    enabled: bool
    status: DocumentIndexStatus
    embedding_model: str | None = None
    error_message: str | None = None
    ingest_stage: Literal["queued", "parsing", "indexing"] | None = None
    pages_done: int | None = None
    pages_total: int | None = None
    uploaded_at: datetime


class KnowledgeBaseItem(BaseModel):
    """知识库列表单项视图（包含所属文档与默认检索配置）。"""

    kb_id: UUID
    name: str
    description: str
    updated_at: datetime
    config: KnowledgeRetrievalConfig
    documents: list[KnowledgeDocumentItem] = Field(default_factory=list)


class CreateKnowledgeBaseRequest(BaseModel):
    """新建知识库请求体（不依赖任何模型）。"""

    name: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]
    description: Annotated[str, StringConstraints(strip_whitespace=True, max_length=500)] = ""


class UpdateKnowledgeBaseRequest(BaseModel):
    """更新知识库名称与描述请求体。"""

    kb_id: UUID
    name: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]
    description: Annotated[str, StringConstraints(strip_whitespace=True, max_length=500)] = ""


class UpdateKnowledgeConfigRequest(BaseModel):
    """更新知识库默认检索/分块策略请求体。"""

    kb_id: UUID
    config: KnowledgeRetrievalConfig


class DeleteKnowledgeBaseRequest(BaseModel):
    """删除知识库请求体。"""

    kb_id: UUID


class ToggleDocumentRequest(BaseModel):
    """切换文档启用状态请求体。"""

    doc_id: UUID
    enabled: bool


class DeleteDocumentRequest(BaseModel):
    """删除文档请求体。"""

    doc_id: UUID


class RetryDocumentRequest(BaseModel):
    """重试失败文档请求体，可选指定新的向量模型。"""

    doc_id: UUID
    embedding_model: str | None = None


class RecommendChunkingRequest(BaseModel):
    doc_id: UUID


class IngestDocumentRequest(BaseModel):
    """确认单文档入库请求体；支持按文档独立指定分块策略与向量模型。"""

    model_config = ConfigDict(extra="forbid")

    doc_id: UUID
    chunking: ChunkingConfig | None = None
    embedding_model: str | None = None


class RetrievePreviewRequest(BaseModel):
    """在线召回测试请求体。"""

    query: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=2000)]
    kb_ids: list[UUID] = Field(min_length=1)
    top_k: int | None = Field(default=None, ge=1, le=20)


class RetrievedChunkItem(BaseModel):
    """单条召回父块响应项。"""

    parent_id: UUID
    kb_id: UUID
    doc_id: UUID
    file_name: str
    section_path: list[str] = Field(default_factory=list)
    content: str
    score: float


class KnowledgeSettingsResponse(BaseModel):
    """用户知识库设置响应（向账号本人回显已保存的 MinerU Token）。"""

    has_mineru_token: bool
    mineru_token: str | None = None
    updated_at: datetime | None = None


class UpdateKnowledgeSettingsRequest(BaseModel):
    """更新用户知识库解析设置请求体；传入空字符串可清除个人 Token。"""

    model_config = ConfigDict(extra="forbid")

    mineru_token: str = Field(default="", max_length=2048)
