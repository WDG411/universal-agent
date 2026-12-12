# 知识库领域的模型引用守卫与向量代际重建插件：由 knowledge 模块向 models 注册，消除反向耦合。

from __future__ import annotations

from collections.abc import Collection
import inspect
from typing import Any
from uuid import UUID

from sqlalchemy import func, or_, select, update
from sqlalchemy.ext.asyncio import AsyncSession

from app.modules.models.reference_guard import (
    register_model_reference_guard,
    register_model_reindex_hook,
)

from .models import ACTIVE_INGESTION_STATUSES, IngestionJob, KnowledgeBase, KnowledgeDocument
from .repository import KnowledgeRepository


class KnowledgeReferenceGuard:
    """知识库与入库任务引用守卫：检查并清理知识库向量/重排引用与活跃入库任务。"""

    def __init__(self, session: AsyncSession) -> None:
        self._session = session

    @property
    def name(self) -> str:
        return "knowledge"

    async def referenced_knowledge_bases(
        self, model_ids: Collection[str], user_id: int,
    ) -> list[str]:
        stmt = (
            select(KnowledgeBase.name)
            .where(
                KnowledgeBase.user_id == user_id,
                or_(
                    KnowledgeBase.embedding_model.in_(model_ids),
                    KnowledgeBase.rerank_model.in_(model_ids),
                ),
            )
            .order_by(KnowledgeBase.name, KnowledgeBase.id)
        )
        return list(await self._session.scalars(stmt))

    async def referenced_ingestion_jobs(
        self, model_ids: Collection[str], user_id: int,
    ) -> list[tuple[str, str, str]]:
        stmt = (
            select(KnowledgeDocument.file_name, KnowledgeBase.name, IngestionJob.status)
            .select_from(IngestionJob)
            .join(KnowledgeDocument, IngestionJob.doc_id == KnowledgeDocument.id)
            .join(KnowledgeBase, KnowledgeDocument.kb_id == KnowledgeBase.id)
            .where(IngestionJob.user_id == user_id, IngestionJob.embedding_model.in_(model_ids))
            .order_by(IngestionJob.id.desc())
        )
        return [
            (file_name, base_name, status)
            for file_name, base_name, status in await self._session.execute(stmt)
        ]

    async def find_references(
        self, user_id: int, model_ids: Collection[str],
    ) -> list[tuple[str, Any]]:
        if not model_ids:
            return []
        bases = await self.referenced_knowledge_bases(model_ids, user_id)
        jobs = await self.referenced_ingestion_jobs(model_ids, user_id)
        refs: list[tuple[str, Any]] = [("knowledge_base", name) for name in bases]
        refs.extend(("ingestion_job", job) for job in jobs)
        return refs

    async def clear_references(self, user_id: int, model_ids: Collection[str]) -> None:
        """强制删除模型前清理知识库向量/重排引用并终止进行中的入库任务。"""
        ids = tuple(model_ids)
        if not ids:
            return
        await self._session.execute(
            update(KnowledgeBase)
            .where(KnowledgeBase.user_id == user_id, KnowledgeBase.embedding_model.in_(ids))
            .values(embedding_model="", updated_at=func.now())
        )
        bases = list(await self._session.scalars(
            select(KnowledgeBase).where(KnowledgeBase.user_id == user_id, KnowledgeBase.rerank_model.in_(ids))
        ))
        for base in bases:
            if not isinstance(base, KnowledgeBase):
                continue
            config = dict(base.config or {})
            config["rerank_model"] = ""
            config["rerank_enabled"] = False
            base.config = config
        failed_jobs = await self._session.execute(
            update(IngestionJob)
            .where(
                IngestionJob.user_id == user_id,
                IngestionJob.embedding_model.in_(ids),
                IngestionJob.status.in_(ACTIVE_INGESTION_STATUSES),
            )
            .values(
                status="failed",
                error_message="关联向量模型已删除",
                started_at=func.coalesce(IngestionJob.started_at, func.now()),
                finished_at=func.now(),
                lease_token=None,
                lease_until=None,
            )
            .returning(IngestionJob.doc_id)
        )
        raw_scalars = failed_jobs.scalars()
        if inspect.isawaitable(raw_scalars):
            raw_scalars = await raw_scalars
        affected_doc_ids = {
            doc_id for doc_id in raw_scalars if isinstance(doc_id, (UUID, str))
        }
        if affected_doc_ids:
            await self._session.execute(
                update(KnowledgeDocument)
                .where(
                    KnowledgeDocument.user_id == user_id,
                    KnowledgeDocument.id.in_(affected_doc_ids),
                    KnowledgeDocument.status == "processing",
                )
                .values(
                    status="failed",
                    parent_chunks=0,
                    child_chunks=0,
                    updated_at=func.now(),
                )
            )


async def queue_knowledge_reindex(
    session: AsyncSession,
    model_id: str,
    catalog_id: UUID,
    user_id: int | None = None,
) -> int:
    """复用知识库仓储在同一数据库事务内完成文档状态切换、重建入队与通知。"""
    return await KnowledgeRepository(session).queue_reindex_for_model(
        model_id, catalog_id, user_id=user_id,
    )


def register_knowledge_model_hooks() -> None:
    """向 models 模块注册知识库引用守卫与向量重建钩子。"""
    register_model_reference_guard("knowledge", KnowledgeReferenceGuard)
    register_model_reindex_hook("knowledge", queue_knowledge_reindex)


__all__ = [
    "KnowledgeReferenceGuard",
    "queue_knowledge_reindex",
    "register_knowledge_model_hooks",
]
