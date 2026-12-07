# 使用同一 SQL 查询核对文档状态和归属，并为命中的父块补齐来源信息。
# 检索范围按文档实际入库成功时记录的向量模型分组，允许同一知识库内的不同文档使用各自最优的向量模型。

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any
from uuid import UUID

from sqlalchemy import case, delete, desc, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.database import open_session

from ..chunk_models import KnowledgeParentChunk
from ..models import IngestionJob, KnowledgeBase, KnowledgeDocument


@dataclass(frozen=True, slots=True)
class KnowledgeIndexConfig:
    kb_id: UUID
    config: dict[str, Any]
    embedding_model: str


@dataclass(frozen=True, slots=True)
class RetrievedParent:
    """召回返回的父块投影，来源字段由关联文档提供。"""

    id: UUID
    kb_id: UUID
    doc_id: UUID
    file_name: str
    section_path: list[str]
    content: str


class ParentChunkRepository:
    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    # 替换单文档父块，提交交给负责文档状态的事务。
    async def replace_for_document(self, doc_id: UUID, chunks: list[KnowledgeParentChunk]) -> None:
        await self.session.execute(delete(KnowledgeParentChunk).where(KnowledgeParentChunk.doc_id == doc_id))
        self.session.add_all(chunks)

    # 文档 ID 提供完整归属。向量留下的孤儿命中无法通过这次回表。
    @classmethod
    async def fetch_enabled_isolated(cls, user_id: int, parent_ids: list[UUID]) -> list[RetrievedParent]:
        if not parent_ids:
            return []
        async with open_session() as session:
            rows = await session.execute(
                select(
                    KnowledgeParentChunk.id,
                    KnowledgeDocument.kb_id,
                    KnowledgeParentChunk.doc_id,
                    KnowledgeDocument.file_name,
                    KnowledgeParentChunk.section_path,
                    KnowledgeParentChunk.content,
                )
                .join(KnowledgeDocument, KnowledgeDocument.id == KnowledgeParentChunk.doc_id)
                .where(
                    KnowledgeDocument.user_id == user_id,
                    KnowledgeParentChunk.id.in_(parent_ids),
                    KnowledgeDocument.enabled.is_(True),
                    KnowledgeDocument.status == "ready",
                )
            )
            return [RetrievedParent(*row) for row in rows]

    # 按范围内已启用且就绪文档的「最近一次成功入库向量模型」聚合索引集合；
    # 同一知识库内不同文档各自使用入库时的向量模型分别检索并融合。
    @classmethod
    async def fetch_scoped_configs(
        cls, user_id: int, kb_ids: Sequence[UUID] | None,
    ) -> list[KnowledgeIndexConfig]:
        async with open_session() as session:
            latest_succeeded = (
                select(IngestionJob.id)
                .where(
                    IngestionJob.doc_id == KnowledgeDocument.id,
                    IngestionJob.status == "succeeded",
                )
                .order_by(IngestionJob.id.desc())
                .limit(1)
                .correlate(KnowledgeDocument)
                .scalar_subquery()
            )
            stmt = (
                select(
                    KnowledgeBase.id,
                    KnowledgeBase.config,
                    IngestionJob.embedding_model,
                )
                .join(KnowledgeDocument, KnowledgeDocument.kb_id == KnowledgeBase.id)
                .join(IngestionJob, IngestionJob.id == latest_succeeded)
                .where(
                    KnowledgeBase.user_id == user_id,
                    KnowledgeDocument.user_id == user_id,
                    KnowledgeDocument.enabled.is_(True),
                    KnowledgeDocument.status == "ready",
                )
            )
            if kb_ids:
                order = case(
                    {kb_id: position for position, kb_id in enumerate(dict.fromkeys(kb_ids))},
                    value=KnowledgeBase.id,
                )
                stmt = stmt.where(KnowledgeBase.id.in_(list(kb_ids))).order_by(order, IngestionJob.embedding_model)
            else:
                stmt = stmt.order_by(desc(KnowledgeBase.updated_at), KnowledgeBase.id, IngestionJob.embedding_model)

            seen: set[tuple[UUID, str]] = set()
            configs: list[KnowledgeIndexConfig] = []
            for kb_id, config, embedding_model in await session.execute(stmt):
                key = (kb_id, embedding_model)
                if not embedding_model or key in seen:
                    continue
                seen.add(key)
                configs.append(KnowledgeIndexConfig(kb_id=kb_id, config=config, embedding_model=embedding_model))
            return configs
