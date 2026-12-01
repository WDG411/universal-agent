# 定义 Agent 所需的最小检索协议。执行引擎依赖这组类型，可用真实知识库或测试替身满足它。

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Protocol, runtime_checkable
from uuid import UUID


# 单条父块证据的标准形状，包含文件、库、文档与章节归属，便于构造可追溯的来源。
@dataclass(frozen=True, slots=True)
class RetrievedChunk:
    parent_id: UUID
    kb_id: UUID
    doc_id: UUID
    file_name: str
    section_path: list[str]
    content: str
    score: float


# 调用方必须显式传递用户范围与当轮模型覆盖，返回值由工具转换为模型上下文和引用数据。
@runtime_checkable
class KnowledgeLookup(Protocol):
    async def __call__(
        self,
        *,
        user_id: int,
        query: str,
        kb_ids: Sequence[UUID] | None,
        top_k: int | None,
        embedding_model: str | None,
        rerank_model: str | None,
        query_model: str | None,
    ) -> Sequence[RetrievedChunk]: ...
