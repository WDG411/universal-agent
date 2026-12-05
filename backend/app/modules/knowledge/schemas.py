# 定义知识库配置、文档状态、入库命令和召回响应。字段与前端协议的 snake_case 约定一致。

from datetime import datetime  # 读取或表示带时间信息的业务值。
from typing import Annotated, Literal  # 引入供本文件共用的 Annotated、Literal。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from pydantic import BaseModel, ConfigDict, Field, StringConstraints  # 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。

# 引入供本文件共用的 ChunkingConfig、ChunkOverlap、ChunkSize、ChunkStrategy。
from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkOverlap, ChunkSize, ChunkStrategy
from app.modules.knowledge.retrieval.query_expansion import QueryStrategy  # 引入 QueryStrategy，供下文使用。

DocumentIndexStatus = Literal["uploaded", "processing", "ready", "failed"]  # 设置DocumentIndexStatus。


# 库级默认值与索引配置并存，文档确认时可覆盖分块三项但仍使用同一索引空间。
class KnowledgeRetrievalConfig(ChunkingConfig):  # 库级默认值与索引配置并存，文档确认时可覆盖分块三项但仍使用同一索引空间。
    """知识库分块与混合检索配置"""

    model_config = ConfigDict(extra="ignore")  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。

    chunk_strategy: ChunkStrategy = "parent_child_markdown"  # 设置chunk_strategy并声明其类型。
    child_chunk_size: ChunkSize = 500  # 设置child_chunk_size并声明其类型。
    child_chunk_overlap: ChunkOverlap = 50  # 设置child_chunk_overlap并声明其类型。
    embedding_model: str = Field(min_length=1)  # 为索引向量模型声明字段约束、默认值或环境别名。
    hybrid_bm25: bool = True  # 设置hybrid_bm25并声明其类型。
    rerank_enabled: bool = True  # 设置rerank_enabled并声明其类型。
    rerank_model: str = Field(default="")  # 为重排模型声明字段约束、默认值或环境别名。
    top_k: int = Field(default=4, ge=1, le=20)  # 为最多返回的命中数声明字段约束、默认值或环境别名。
    query_strategy: QueryStrategy = "single"  # 设置query_strategy并声明其类型。

    def chunking(self) -> ChunkingConfig:  # 声明 chunking 入口，具体输入和返回值由签名约束。
        return ChunkingConfig.model_validate(self.model_dump(include=set(ChunkingConfig.model_fields)))  # 返回校验并构造数据模型。


class KnowledgeDocumentItem(BaseModel):  # 定义 KnowledgeDocumentItem 的数据结构与行为。
    """文档列表单项视图"""

    doc_id: UUID  # 声明文档 ID的类型约束。
    name: str  # 声明name的类型约束。
    size_bytes: int  # 声明size_bytes的类型约束。
    file_type: str  # 声明file_type的类型约束。
    parent_chunks: int  # 声明父块列表或数量的类型约束。
    child_chunks: int  # 声明子块列表或数量的类型约束。
    enabled: bool  # 声明是否启用的类型约束。
    status: DocumentIndexStatus  # 声明当前状态的类型约束。
    error_message: str | None = None  # 设置error_message并声明其类型。
    ingest_stage: Literal["queued", "parsing", "indexing"] | None = None  # 设置ingest_stage并声明其类型。
    pages_done: int | None = None  # 设置已完成的原文页数并声明其类型。
    pages_total: int | None = None  # 设置原文总页数并声明其类型。
    uploaded_at: datetime  # 声明uploaded_at的类型约束。


class KnowledgeBaseItem(BaseModel):  # 定义 KnowledgeBaseItem 的数据结构与行为。
    """知识库列表单项视图（包含所属文档与检索配置）"""

    kb_id: UUID  # 声明知识库 ID的类型约束。
    name: str  # 声明name的类型约束。
    description: str  # 声明可读约束说明的类型约束。
    updated_at: datetime  # 声明updated_at的类型约束。
    config: KnowledgeRetrievalConfig  # 声明执行配置的类型约束。
    documents: list[KnowledgeDocumentItem] = Field(default_factory=list)  # 为documents声明字段约束、默认值或环境别名。


class CreateKnowledgeBaseRequest(BaseModel):  # 定义 CreateKnowledgeBaseRequest 的数据结构与行为。
    """新建知识库请求体"""

    name: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]  # 声明name的类型约束。
    description: Annotated[str, StringConstraints(strip_whitespace=True, max_length=500)] = ""  # 设置可读约束说明并声明其类型。


class UpdateKnowledgeBaseRequest(BaseModel):  # 定义 UpdateKnowledgeBaseRequest 的数据结构与行为。
    """更新知识库名称与描述请求体"""

    kb_id: UUID  # 声明知识库 ID的类型约束。
    name: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]  # 声明name的类型约束。
    description: Annotated[str, StringConstraints(strip_whitespace=True, max_length=500)] = ""  # 设置可读约束说明并声明其类型。


class UpdateKnowledgeConfigRequest(BaseModel):  # 定义 UpdateKnowledgeConfigRequest 的数据结构与行为。
    """更新知识库检索/分块策略请求体"""

    kb_id: UUID  # 声明知识库 ID的类型约束。
    config: KnowledgeRetrievalConfig  # 声明执行配置的类型约束。


class DeleteKnowledgeBaseRequest(BaseModel):  # 定义 DeleteKnowledgeBaseRequest 的数据结构与行为。
    """删除知识库请求体"""

    kb_id: UUID  # 声明知识库 ID的类型约束。


class ToggleDocumentRequest(BaseModel):  # 定义 ToggleDocumentRequest 的数据结构与行为。
    """切换文档启用状态请求体"""

    doc_id: UUID  # 声明文档 ID的类型约束。
    enabled: bool  # 声明是否启用的类型约束。


class DeleteDocumentRequest(BaseModel):  # 定义 DeleteDocumentRequest 的数据结构与行为。
    """删除文档请求体"""

    doc_id: UUID  # 声明文档 ID的类型约束。


class RetryDocumentRequest(BaseModel):  # 定义 RetryDocumentRequest 的数据结构与行为。
    doc_id: UUID  # 声明文档 ID的类型约束。


class RecommendChunkingRequest(BaseModel):  # 定义 RecommendChunkingRequest 的数据结构与行为。
    doc_id: UUID  # 声明文档 ID的类型约束。


# 省略 chunking 则沿用库当前默认值；传入时按文档分块字段严格校验。
class IngestDocumentRequest(BaseModel):  # 省略 chunking 则沿用库当前默认值；传入时按文档分块字段严格校验。
    model_config = ConfigDict(extra="forbid")  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。

    doc_id: UUID  # 声明文档 ID的类型约束。
    chunking: ChunkingConfig | None = None  # 设置本次入库的分块策略并声明其类型。


class RetrievePreviewRequest(BaseModel):  # 定义 RetrievePreviewRequest 的数据结构与行为。
    """在线召回测试请求体"""

    query: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=2000)]  # 声明检索查询的类型约束。
    kb_ids: list[UUID] = Field(min_length=1)  # 为知识库 ID 列表声明字段约束、默认值或环境别名。
    top_k: int | None = Field(default=None, ge=1, le=20)  # 为最多返回的命中数声明字段约束、默认值或环境别名。


class RetrievedChunkItem(BaseModel):  # 定义 RetrievedChunkItem 的数据结构与行为。
    """单条召回父块响应项"""

    parent_id: UUID  # 声明父块 ID的类型约束。
    kb_id: UUID  # 声明知识库 ID的类型约束。
    doc_id: UUID  # 声明文档 ID的类型约束。
    file_name: str  # 声明用户原始文件名的类型约束。
    section_path: list[str] = Field(default_factory=list)  # 为章节层级声明字段约束、默认值或环境别名。
    content: str  # 声明正文内容的类型约束。
    score: float  # 声明相关性分数的类型约束。


class KnowledgeSettingsResponse(BaseModel):
    """用户知识库设置响应（向账号本人回显已保存的 MinerU Token）。"""

    has_mineru_token: bool
    mineru_token: str | None = None
    updated_at: datetime | None = None


class UpdateKnowledgeSettingsRequest(BaseModel):
    """更新用户知识库解析设置请求体；传入空字符串可清除个人 Token。"""

    model_config = ConfigDict(extra="forbid")

    mineru_token: str = Field(default="", max_length=2048)
