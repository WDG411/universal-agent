# 按照 Markdown 标题或固定窗口划分父块，再对父块递归生成向量子块。语义上下文保存在父块，召回粒度由子块控制。

from __future__ import annotations

from uuid import UUID, uuid4

from langchain_core.documents import Document
from langchain_text_splitters import (
    MarkdownHeaderTextSplitter,
    RecursiveCharacterTextSplitter,
)

from ..exceptions import DocumentParseError
from ..chunk_models import KnowledgeParentChunk

MAX_PARENT_CHUNK_CHARS = 2200
_SEPARATORS = ["\n\n", "\n", "。", "；", ";", "，", ",", " ", ""]


class ParentChildSplitter:
    """Small-to-Big 父子文档切分器：父块入 PostgreSQL 保留完整上下文，子块入 Milvus 提升召回精度"""

    _HEADERS_TO_SPLIT_ON = [
        ("#", "h1"),
        ("##", "h2"),
        ("###", "h3"),
        ("####", "h4"),
    ]

    # 为父块和子块生成共享归属信息，并为子块的标题前缀留出限制内的窗口。
    @classmethod
    def split(
        cls,
        markdown: str,
        *,
        user_id: int,
        kb_id: UUID,
        doc_id: UUID,
        file_name: str,
        chunk_strategy: str,
        child_chunk_size: int,
        child_chunk_overlap: int,
    ) -> tuple[list[KnowledgeParentChunk], list[Document]]:
        """将 Markdown 切分为 `(父语义块 ORM 列表, 子向量块 Document 列表)`"""
        cleaned = markdown.strip()
        if not cleaned:
            raise DocumentParseError("文档正文为空，无法切分")

        if chunk_strategy == "recursive_character":
            raw_parents = cls._split_recursive_parents(cleaned, child_chunk_size)
        else:
            raw_parents = cls._split_markdown_parents(cleaned)

        parent_chunks: list[KnowledgeParentChunk] = []
        child_chunks: list[Document] = []

        for section_path, parent_text in raw_parents:
            parent_id = uuid4()
            parent = KnowledgeParentChunk(
                id=parent_id,
                kb_id=kb_id,
                doc_id=doc_id,
                user_id=user_id,
                file_name=file_name,
                section_path=section_path,
                content=parent_text,
            )
            parent_chunks.append(parent)

            header_prefix = f"{' > '.join(section_path)}\n" if section_path else ""
            # 保留至少一半容量给正文，完整章节路径保存在父块中。
            header_prefix = header_prefix[:child_chunk_size // 2].rstrip()
            if header_prefix:
                header_prefix += "\n"
            body_size = child_chunk_size - len(header_prefix)
            child_splitter = RecursiveCharacterTextSplitter(
                chunk_size=body_size,
                chunk_overlap=min(child_chunk_overlap, body_size // 2),
                separators=_SEPARATORS,
                keep_separator="end",
            )
            sub_docs = child_splitter.create_documents(
                [parent_text],
                metadatas=[
                    {
                        "user_id": int(user_id),
                        "kb_id": str(kb_id),
                        "doc_id": str(doc_id),
                        "parent_id": str(parent_id),
                    }
                ],
            )
            for child in sub_docs:
                child.page_content = f"{header_prefix}{child.page_content}".strip()
                child_chunks.append(child)

        return parent_chunks, child_chunks

    # 以章节路径组织 Markdown 内容，过长章节进一步限制父块长度。
    @classmethod
    def _split_markdown_parents(cls, markdown: str) -> list[tuple[list[str], str]]:
        md_splitter = MarkdownHeaderTextSplitter(
            headers_to_split_on=cls._HEADERS_TO_SPLIT_ON,
            strip_headers=True,
        )
        sections = md_splitter.split_text(markdown)
        guard_splitter = RecursiveCharacterTextSplitter(
            chunk_size=MAX_PARENT_CHUNK_CHARS,
            chunk_overlap=120,
            separators=_SEPARATORS,
            keep_separator="end",
        )

        results: list[tuple[list[str], str]] = []
        for sec in sections:
            text = sec.page_content.strip()
            if not text:
                continue
            section_path = [str(v) for v in sec.metadata.values() if str(v).strip()]
            if len(text) <= MAX_PARENT_CHUNK_CHARS:
                results.append((section_path, text))
            else:
                for sub_text in guard_splitter.split_text(text):
                    if sub_text.strip():
                        results.append((section_path, sub_text.strip()))
        return results

    # 无稳定标题层级的正文按字符和分隔符切分。
    @staticmethod
    def _split_recursive_parents(markdown: str, child_chunk_size: int) -> list[tuple[list[str], str]]:
        parent_size = min(max(child_chunk_size * 3, 1200), MAX_PARENT_CHUNK_CHARS)
        splitter = RecursiveCharacterTextSplitter(
            chunk_size=parent_size,
            chunk_overlap=120,
            separators=_SEPARATORS,
            keep_separator="end",
        )
        return [([], piece.strip()) for piece in splitter.split_text(markdown) if piece.strip()]
