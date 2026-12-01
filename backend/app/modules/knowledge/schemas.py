from datetime import datetime
from typing import Annotated, Literal
from uuid import UUID

from pydantic import BaseModel, Field, StringConstraints, model_validator

from app.rag.query_expansion import QueryStrategy

ChunkStrategy = Literal["parent_child_markdown", "recursive_character"]
DocumentIndexStatus = Literal["processing", "ready", "failed"]


class KnowledgeRetrievalConfig(BaseModel):
    """知识库分块与混合检索配置"""

    chunk_strategy: ChunkStrategy = "parent_child_markdown"
    child_chunk_size: int = Field(default=500, ge=128, le=2000)
    child_chunk_overlap: int = Field(default=50, ge=0, le=500)
    embedding_model: str = Field(min_length=1)
    hybrid_bm25: bool = True
    rerank_enabled: bool = True
    rerank_model: str = Field(min_length=1)
    top_k: int = Field(default=4, ge=1, le=20)
    query_strategy: QueryStrategy = "single"

    @model_validator(mode="after")
    def _validate_overlap(self) -> "KnowledgeRetrievalConfig":
        if self.child_chunk_overlap >= self.child_chunk_size:
            raise ValueError("child_chunk_overlap 必须小于 child_chunk_size")
        return self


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
