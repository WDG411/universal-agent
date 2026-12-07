"""Agent 执行引擎与知识库模块之间的最小检索协议 Seam（支持真实实现与测试替身）。"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Protocol, runtime_checkable
from uuid import UUID


@dataclass(frozen=True, slots=True)
class RetrievedChunk:
    """单条父块证据标准快照，包含文件、库、文档与章节归属。"""

    parent_id: UUID
    kb_id: UUID
    doc_id: UUID
    file_name: str
    section_path: list[str]
    content: str
    score: float


@runtime_checkable
class KnowledgeLookup(Protocol):
    """知识库混合检索协议。"""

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


@runtime_checkable
class ScopedEmbeddingsLookup(Protocol):
    """查询指定知识库范围内已入库文档使用的向量模型集合，避免 runs 模块直连 knowledge 内部仓储。"""

    async def __call__(
        self,
        user_id: int,
        kb_ids: Sequence[UUID],
    ) -> Sequence[str]: ...
