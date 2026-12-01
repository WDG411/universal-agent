# 管理知识库与文档的 SQL 读写边界。业务层负责选定操作范围，仓储负责提交状态与触发通知。

from datetime import datetime, timezone
from typing import Any
from uuid import UUID

from sqlalchemy import desc, select
from sqlalchemy.ext.asyncio import AsyncSession

from .chunk_models import KnowledgeParentChunk
from .retrieval.repository import ParentChunkRepository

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

    # 按用户和知识库联合查询。配置修改等事务可获取行锁。
    async def get_owned_kb(self, user_id: int, kb_id: UUID, *, lock: bool = False) -> KnowledgeBase | None:
        stmt = select(KnowledgeBase).where(
            KnowledgeBase.id == kb_id,
            KnowledgeBase.user_id == user_id,
        )
        return await self.session.scalar(stmt.with_for_update() if lock else stmt)

    # 按用户和文档联合查询。加锁读刷新会话内实体，使并发后判断基于最新状态。
    async def get_owned_doc(self, user_id: int, doc_id: UUID, *, lock: bool = False) -> KnowledgeDocument | None:
        stmt = select(KnowledgeDocument).where(
            KnowledgeDocument.id == doc_id,
            KnowledgeDocument.user_id == user_id,
        )
        if lock:
            stmt = stmt.with_for_update().execution_options(populate_existing=True)
        return await self.session.scalar(stmt)

    # 按创建顺序领取 processing 文档，由 Worker 持有队列消费锁。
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

    # 写入原文件引用和待入库状态，提交后通知列表刷新。
    async def create_document(self, doc: KnowledgeDocument) -> KnowledgeDocument:
        self.session.add(doc)
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    # 冻结本轮入库设置并切换到 queued，Worker 才能领取。
    async def queue_document(self, doc: KnowledgeDocument, config: dict[str, Any]) -> None:
        doc.ingest_config = config
        doc.status = "processing"
        doc.ingest_stage = "queued"
        doc.error_message = None
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()

    # 在同一业务事务内写父块、更新统计和发布就绪状态。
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

    # 保留失败原因与文档标识，让客户端按原配置重试。
    async def mark_document_failed(self, doc: KnowledgeDocument, error_message: str) -> KnowledgeDocument:
        doc.status = "failed"
        doc.ingest_stage = None
        doc.error_message = error_message[:1000]
        doc.updated_at = datetime.now(timezone.utc)
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    # 控制该文档是否参加召回，向量无需随开关重写。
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
