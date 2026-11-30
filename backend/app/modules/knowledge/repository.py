from datetime import datetime, timezone
from typing import Any
from uuid import UUID

from sqlalchemy import desc, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.rag import KnowledgeParentChunk, ParentChunkRepository

from .models import KnowledgeBase, KnowledgeDocument
from .notifications import notify_ingestion_change


class KnowledgeRepository:
    """知识库元数据与父块事务仓储（操作 biz Schema）"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session
        self.parent_repo = ParentChunkRepository(session)

    async def list_kbs_by_user(self, user_id: int) -> list[KnowledgeBase]:
        stmt = (
            select(KnowledgeBase)
            .where(KnowledgeBase.user_id == user_id)
            .order_by(desc(KnowledgeBase.updated_at))
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    async def list_docs_by_user(self, user_id: int) -> list[KnowledgeDocument]:
        stmt = (
            select(KnowledgeDocument)
            .where(KnowledgeDocument.user_id == user_id)
            .order_by(desc(KnowledgeDocument.created_at))
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    async def list_owned_kbs_by_ids(self, user_id: int, kb_ids: list[UUID]) -> list[KnowledgeBase]:
        if not kb_ids:
            return []
        stmt = select(KnowledgeBase).where(
            KnowledgeBase.user_id == user_id,
            KnowledgeBase.id.in_(kb_ids),
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    async def get_owned_kb(self, user_id: int, kb_id: UUID, *, lock: bool = False) -> KnowledgeBase | None:
        stmt = select(KnowledgeBase).where(
            KnowledgeBase.id == kb_id,
            KnowledgeBase.user_id == user_id,
        )
        return await self.session.scalar(stmt.with_for_update() if lock else stmt)

    async def get_owned_doc(self, user_id: int, doc_id: UUID, *, lock: bool = False) -> KnowledgeDocument | None:
        stmt = select(KnowledgeDocument).where(
            KnowledgeDocument.id == doc_id,
            KnowledgeDocument.user_id == user_id,
        )
        if lock:
            stmt = stmt.with_for_update().execution_options(populate_existing=True)
        return await self.session.scalar(stmt)

    async def next_pending_document(self) -> KnowledgeDocument | None:
        stmt = (
            select(KnowledgeDocument)
            .where(KnowledgeDocument.status == "processing")
            .order_by(KnowledgeDocument.created_at, KnowledgeDocument.id)
            .limit(1)
        )
        return await self.session.scalar(stmt)

    async def create_kb(
        self,
        *,
        user_id: int,
        name: str,
        description: str,
        config: dict[str, Any],
    ) -> KnowledgeBase:
        kb = KnowledgeBase(
            user_id=user_id,
            name=name,
            description=description,
            config=config,
        )
        self.session.add(kb)
        await self.session.commit()
        await self.session.refresh(kb)
        return kb

    async def update_kb_config(self, kb: KnowledgeBase, config: dict[str, Any]) -> KnowledgeBase:
        kb.config = config
        kb.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(kb)
        return kb

    async def list_docs_by_kb(self, kb_id: UUID) -> list[KnowledgeDocument]:
        stmt = (
            select(KnowledgeDocument)
            .where(KnowledgeDocument.kb_id == kb_id)
            .order_by(desc(KnowledgeDocument.created_at))
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    async def create_document(self, doc: KnowledgeDocument) -> KnowledgeDocument:
        self.session.add(doc)
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    async def mark_document_ready(
        self,
        *,
        doc: KnowledgeDocument,
        kb: KnowledgeBase,
        parent_chunks: list[KnowledgeParentChunk],
        child_count: int,
    ) -> KnowledgeDocument:
        await self.parent_repo.replace_for_document(doc.id, parent_chunks)
        now = datetime.now(timezone.utc)
        doc.status = "ready"
        doc.ingest_stage = None
        doc.error_message = None
        doc.parent_chunks = len(parent_chunks)
        doc.child_chunks = child_count
        doc.updated_at = now
        kb.updated_at = now
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    async def mark_document_failed(self, doc: KnowledgeDocument, error_message: str) -> KnowledgeDocument:
        doc.status = "failed"
        doc.ingest_stage = None
        doc.error_message = error_message[:1000]
        doc.updated_at = datetime.now(timezone.utc)
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    async def set_document_enabled(self, doc: KnowledgeDocument, enabled: bool) -> KnowledgeDocument:
        doc.enabled = enabled
        doc.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    async def delete_document(self, doc: KnowledgeDocument) -> None:
        await self.session.delete(doc)
        await self.session.commit()

    async def delete_kb(self, kb: KnowledgeBase) -> None:
        await self.session.delete(kb)
        await self.session.commit()
