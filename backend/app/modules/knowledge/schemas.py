# 定义知识库配置、文档状态、入库命令和召回响应。字段与前端协议的 snake_case 约定一致。

from datetime import datetime
from typing import Annotated, Literal
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field, StringConstraints

from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkOverlap, ChunkSize, ChunkStrategy
from app.modules.knowledge.retrieval.query_expansion import QueryStrategy

DocumentIndexStatus = Literal["uploaded", "processing", "ready", "failed"]


# 库级默认值与索引配置并存，文档确认时可覆盖分块三项但仍使用同一索引空间。
class KnowledgeRetrievalConfig(ChunkingConfig):
    """知识库分块与混合检索配置"""

    model_config = ConfigDict(extra="ignore")

    chunk_strategy: ChunkStrategy = "parent_child_markdown"
    child_chunk_size: ChunkSize = 500
    child_chunk_overlap: ChunkOverlap = 50
    embedding_model: str = Field(min_length=1)
    hybrid_bm25: bool = True
    rerank_enabled: bool = True
    rerank_model: str = Field(min_length=1)
    top_k: int = Field(default=4, ge=1, le=20)
    query_strategy: QueryStrategy = "single"

    def chunking(self) -> ChunkingConfig:
        return ChunkingConfig.model_validate(self.model_dump(include=set(ChunkingConfig.model_fields)))


class KnowledgeDocumentItem(BaseModel):
    """文档列表单项视图"""

    doc_id: UUID
    name: str
    size_bytes: int
    file_type: str
    parent_chunks: int
    child_chunks: int
    enabled: bool
    status: DocumentIndexStatus
    error_message: str | None = None
    ingest_stage: Literal["queued", "parsing", "indexing"] | None = None
    pages_done: int | None = None
    pages_total: int | None = None
    uploaded_at: datetime


class KnowledgeBaseItem(BaseModel):
    """知识库列表单项视图（包含所属文档与检索配置）"""

    kb_id: UUID
    name: str
    description: str
    updated_at: datetime
    config: KnowledgeRetrievalConfig
    documents: list[KnowledgeDocumentItem] = Field(default_factory=list)


class CreateKnowledgeBaseRequest(BaseModel):
    """新建知识库请求体"""

    name: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]
    description: Annotated[str, StringConstraints(strip_whitespace=True, max_length=500)] = ""


class UpdateKnowledgeConfigRequest(BaseModel):
    """更新知识库检索/分块策略请求体"""

    kb_id: UUID
    config: KnowledgeRetrievalConfig


class DeleteKnowledgeBaseRequest(BaseModel):
    """删除知识库请求体"""

    kb_id: UUID


class ToggleDocumentRequest(BaseModel):
    """切换文档启用状态请求体"""

    doc_id: UUID
    enabled: bool


class DeleteDocumentRequest(BaseModel):
    """删除文档请求体"""

    doc_id: UUID


class RetryDocumentRequest(BaseModel):
    doc_id: UUID


class RecommendChunkingRequest(BaseModel):
    doc_id: UUID


# 省略 chunking 则沿用库当前默认值；传入时按文档分块字段严格校验。
class IngestDocumentRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    doc_id: UUID
    chunking: ChunkingConfig | None = None


class RetrievePreviewRequest(BaseModel):
    """在线召回测试请求体"""

    query: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=2000)]
    kb_ids: list[UUID] = Field(min_length=1)
    top_k: int | None = Field(default=None, ge=1, le=20)


class RetrievedChunkItem(BaseModel):
    """单条召回父块响应项"""

    parent_id: UUID
    kb_id: UUID
    doc_id: UUID
    file_name: str
    section_path: list[str] = Field(default_factory=list)
    content: str
    score: float
