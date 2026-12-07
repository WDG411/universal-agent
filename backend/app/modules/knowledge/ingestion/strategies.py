"""入库流程使用的领域数据和可替换步骤。"""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Protocol
from uuid import UUID

if TYPE_CHECKING:
    from .parse_checkpoint import ParseCheckpoint


@dataclass(frozen=True, slots=True)
class ParentChunk:
    id: UUID
    doc_id: UUID
    section_path: list[str]
    content: str


@dataclass(frozen=True, slots=True)
class ChildChunk:
    content: str
    user_id: int
    kb_id: UUID
    doc_id: UUID
    parent_id: UUID


class DocumentParser(Protocol):
    async def __call__(self, file_path: Path, *, checkpoint: ParseCheckpoint, mineru_token: str | None = None) -> str: ...


TitleNormalizer = Callable[[Path, str, int], Awaitable[str]]


class MarkdownRepairer(Protocol):
    async def __call__(
        self,
        file_path: Path,
        raw_markdown: str,
        user_id: int,
        *,
        checkpoint: ParseCheckpoint | None = None,
    ) -> str: ...


class Chunker(Protocol):
    def split(
        self,
        markdown: str,
        *,
        user_id: int,
        kb_id: UUID,
        doc_id: UUID,
        chunk_strategy: str,
        child_chunk_size: int,
        child_chunk_overlap: int,
    ) -> tuple[list[ParentChunk], list[ChildChunk]]: ...

    def split_children(
        self,
        parents: list[ParentChunk],
        *,
        user_id: int,
        kb_id: UUID,
        child_chunk_size: int,
        child_chunk_overlap: int,
    ) -> list[ChildChunk]: ...


class VectorIndex(Protocol):
    """已绑定到指定模型代际，可清理同一文档的半成品。"""

    async def clear_document(self, doc_id: UUID) -> None: ...

    async def write(self, children: list[ChildChunk]) -> None: ...


# 返回 None 表示当前目录已无法打开请求的代际，由流程重新核对任务目标。
OpenVectorIndex = Callable[[str, UUID, int], Awaitable[VectorIndex | None]]


@dataclass(frozen=True, slots=True)
class IngestionStrategies:
    parse: DocumentParser
    normalize_titles: TitleNormalizer
    chunker: Chunker
    open_index: OpenVectorIndex
    repair_markdown: MarkdownRepairer | None = None
