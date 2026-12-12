# 管理知识库与文档的 SQL 读写边界。业务层负责选定操作范围，仓储负责提交状态与触发通知。

from datetime import datetime, timezone
from typing import Any
from uuid import UUID

from sqlalchemy import delete, desc, select, text
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import settings
from app.infra.mq import ROUTING_KNOWLEDGE_INGEST_REQUESTED, enqueue_outbox_event
from app.modules.models.models import ModelEntry

from .chunk_models import KnowledgeParentChunk
from .ingestion.strategies import ParentChunk
from .models import IngestionJob, KnowledgeBase, KnowledgeDocument, KnowledgeUserSettings
from .notifications import notify_ingestion_change, notify_ingestion_queued
from .retrieval.repository import ParentChunkRepository


class KnowledgeRepository:
    """知识库、文档、入库尝试与父块的短事务边界。"""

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

    async def latest_job(self, doc_id: UUID) -> IngestionJob | None:
        return await self.session.scalar(
            select(IngestionJob).where(IngestionJob.doc_id == doc_id).order_by(IngestionJob.id.desc()).limit(1)
        )

    # 全局消费锁由 Worker 持有。异常退出留下的解析或索引任务也可重新领取。
    async def create_kb(
        self,
        *,
        user_id: int,
        name: str,
        description: str,
        config: dict[str, Any],
        embedding_model: str,
    ) -> KnowledgeBase:
        kb = KnowledgeBase(
            user_id=user_id,
            name=name,
            description=description,
            config=config,
            embedding_model=embedding_model,
        )
        self.session.add(kb)
        await self.session.commit()
        await self.session.refresh(kb)
        return kb

    async def update_kb_meta(
        self, kb: KnowledgeBase, *, name: str, description: str,
    ) -> KnowledgeBase:
        kb.name = name
        kb.description = description
        kb.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(kb)
        return kb

    async def update_kb_config(
        self, kb: KnowledgeBase, config: dict[str, Any], embedding_model: str,
    ) -> KnowledgeBase:
        kb.config = config
        kb.embedding_model = embedding_model
        kb.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(kb)
        return kb

    # 用一条查询投影文档和最新尝试，避免入库状态切换时混读两个事务快照。
    async def list_documents_with_jobs(
        self, user_id: int, kb_id: UUID | None = None,
    ) -> list[tuple[KnowledgeDocument, IngestionJob | None]]:
        latest = (
            select(IngestionJob.id)
            # 关联查询只看当前文档的尝试。ID 最大的是最近一次提交。
            .where(IngestionJob.doc_id == KnowledgeDocument.id)
            .order_by(IngestionJob.id.desc())
            .limit(1)
            .correlate(KnowledgeDocument)
            .scalar_subquery()
        )
        stmt = (
            select(KnowledgeDocument, IngestionJob)
            # 外连接保留还未提交入库的 uploaded 文档，此时任务对象为 None。
            .outerjoin(IngestionJob, IngestionJob.id == latest)
            .where(KnowledgeDocument.user_id == user_id)
            .order_by(KnowledgeDocument.created_at.desc())
        )
        if kb_id is not None:
            stmt = stmt.where(KnowledgeDocument.kb_id == kb_id)
        return [(doc, job) for doc, job in await self.session.execute(stmt)]

    async def list_docs_by_kb(self, kb_id: UUID) -> list[KnowledgeDocument]:
        stmt = (
            select(KnowledgeDocument)
            .where(KnowledgeDocument.kb_id == kb_id)
            .order_by(desc(KnowledgeDocument.created_at))
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    # 写入原文件引用和待入库状态，提交后通知列表刷新；可选在同一事务内写入 Outbox 事件。
    async def create_document(
        self,
        doc: KnowledgeDocument,
        *,
        outbox_event: tuple[str, str, dict[str, Any]] | None = None,
    ) -> KnowledgeDocument:
        self.session.add(doc)
        if outbox_event is not None:
            event_key, routing_key, payload = outbox_event
            await enqueue_outbox_event(
                self.session, event_key=event_key, routing_key=routing_key, payload=payload,
            )
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    # 原子提交文档处理态和独立尝试。重试追加一行，保留此前的执行结果。
    async def queue_document(
        self, doc: KnowledgeDocument, chunking: dict[str, Any], embedding_model: str, *, reuse_parent_chunks: bool = False,
    ) -> IngestionJob:
        # 创建不可变的本次入库参数快照，后续只更新阶段、错误和时间。
        job = IngestionJob(
            user_id=doc.user_id,
            doc_id=doc.id, chunking=chunking, embedding_model=embedding_model, reuse_parent_chunks=reuse_parent_chunks,
            catalog_id=await self.session.scalar(select(ModelEntry.catalog_id).where(ModelEntry.id == embedding_model)),
        )
        # 任务插入和文档进入 processing 使用同一个提交，避免队列漏领。
        self.session.add(job)
        doc.status = "processing"
        doc.updated_at = datetime.now(timezone.utc)
        if settings.rabbitmq.enabled:
            await self.session.flush()
            await enqueue_outbox_event(
                self.session,
                event_key=f"knowledge.ingest:job:{job.id}",
                routing_key=ROUTING_KNOWLEDGE_INGEST_REQUESTED,
                payload={
                    "job_id": job.id,
                    "doc_id": str(doc.id),
                    "kb_id": str(doc.kb_id),
                    "user_id": doc.user_id,
                    "stage": "queued",
                },
            )
        await notify_ingestion_queued(self.session)
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        return job

    async def get_parent_chunks_for_reindex(self, doc_id: UUID) -> list[ParentChunk]:
        stmt = (
            select(KnowledgeParentChunk)
            .where(KnowledgeParentChunk.doc_id == doc_id)
            .order_by(KnowledgeParentChunk.chunk_index.asc(), KnowledgeParentChunk.id.asc())
        )
        rows = await self.session.scalars(stmt)
        return [
            ParentChunk(id=row.id, doc_id=row.doc_id, section_path=row.section_path, content=row.content)
            for row in rows
        ]

    # 在同一业务事务内写父块、更新统计和发布就绪状态。
    async def mark_document_ready(
        self,
        *,
        doc: KnowledgeDocument,
        job: IngestionJob,
        kb: KnowledgeBase,
        parent_chunks: list[ParentChunk],
        child_count: int,
    ) -> KnowledgeDocument:
        if not job.reuse_parent_chunks:
            rows = [
                KnowledgeParentChunk(
                    id=chunk.id,
                    doc_id=doc.id,
                    chunk_index=idx,
                    section_path=chunk.section_path,
                    content=chunk.content,
                )
                for idx, chunk in enumerate(parent_chunks)
            ]
            await self.parent_repo.replace_for_document(doc.id, rows)
        now = datetime.now(timezone.utc)
        finished_at = max(now, job.started_at) if job.started_at is not None else now
        # 父块、计数及文档状态一起成功后才能被 PostgreSQL 检索回表使用。
        doc.status = "ready"
        # 同一次提交结束尝试，部分索引会自动移除该活跃任务。
        job.status = "succeeded"
        job.lease_token = None
        job.lease_until = None
        job.finished_at = finished_at
        doc.parent_chunks = len(parent_chunks)
        doc.child_chunks = child_count
        doc.updated_at = now
        kb.updated_at = now
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()
        return doc

    # 保留这次尝试的失败详情，由文档记录提供当前可用性状态。
    async def mark_document_failed(self, doc: KnowledgeDocument, job: IngestionJob, error_message: str) -> None:
        now = datetime.now(timezone.utc)
        if job.started_at is None:
            job.started_at = max(now, job.queued_at) if job.queued_at is not None else now
        finished_at = max(now, job.started_at)
        doc.status = "failed"
        doc.updated_at = now
        job.status = "failed"
        job.lease_token = None
        job.lease_until = None
        # 失败详情按列长截断，并保留在历史尝试行供定位问题。
        job.error_message = error_message[:1000]
        job.finished_at = finished_at
        await notify_ingestion_change(self.session, doc.user_id)
        await self.session.commit()

    # 控制该文档是否参加召回，向量无需随开关重写。
    async def set_document_enabled(self, doc: KnowledgeDocument, enabled: bool) -> KnowledgeDocument:
        doc.enabled = enabled
        doc.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(doc)
        return doc

    async def delete_document(
        self,
        doc: KnowledgeDocument,
        *,
        outbox_event: tuple[str, str, dict[str, Any]] | None = None,
    ) -> None:
        """遵循逻辑外键规范：显式级联删除该文档的父块与入库尝试，再删除文档记录（可选同事务写 Outbox）。"""
        await self.session.execute(delete(KnowledgeParentChunk).where(KnowledgeParentChunk.doc_id == doc.id))
        await self.session.execute(delete(IngestionJob).where(IngestionJob.doc_id == doc.id))
        await self.session.delete(doc)
        if outbox_event is not None:
            event_key, routing_key, payload = outbox_event
            await enqueue_outbox_event(
                self.session, event_key=event_key, routing_key=routing_key, payload=payload,
            )
        await self.session.commit()

    async def delete_kb(
        self,
        kb: KnowledgeBase,
        *,
        outbox_event: tuple[str, str, dict[str, Any]] | None = None,
    ) -> None:
        """遵循逻辑外键规范：显式级联删除知识库下全部文档的父块、入库尝试与文档记录，再删除知识库（可选同事务写 Outbox）。"""
        doc_ids = list(
            await self.session.scalars(select(KnowledgeDocument.id).where(KnowledgeDocument.kb_id == kb.id))
        )
        if doc_ids:
            await self.session.execute(delete(KnowledgeParentChunk).where(KnowledgeParentChunk.doc_id.in_(doc_ids)))
            await self.session.execute(delete(IngestionJob).where(IngestionJob.doc_id.in_(doc_ids)))
            await self.session.execute(delete(KnowledgeDocument).where(KnowledgeDocument.id.in_(doc_ids)))
        await self.session.delete(kb)
        if outbox_event is not None:
            event_key, routing_key, payload = outbox_event
            await enqueue_outbox_event(
                self.session, event_key=event_key, routing_key=routing_key, payload=payload,
            )
        await self.session.commit()

    async def get_user_settings(self, user_id: int) -> KnowledgeUserSettings | None:
        return await self.session.get(KnowledgeUserSettings, user_id)

    async def save_mineru_token(self, user_id: int, ciphertext: bytes | None) -> KnowledgeUserSettings:
        now = datetime.now(timezone.utc)
        record = await self.session.get(KnowledgeUserSettings, user_id)
        if record is None:
            record = KnowledgeUserSettings(
                user_id=user_id,
                mineru_token_ciphertext=ciphertext,
                created_at=now,
                updated_at=now,
            )
            self.session.add(record)
        else:
            record.mineru_token_ciphertext = ciphertext
            record.updated_at = now
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def list_vector_generations_for_doc(self, doc_id: UUID) -> list[tuple[str, UUID]]:
        stmt = (
            select(IngestionJob.embedding_model, IngestionJob.catalog_id)
            .where(IngestionJob.doc_id == doc_id, IngestionJob.catalog_id.is_not(None))
            .distinct()
        )
        return [(model, cid) for model, cid in (await self.session.execute(stmt)).all() if cid is not None]

    async def list_vector_generations_for_kb(self, kb_id: UUID) -> list[tuple[str, UUID]]:
        stmt = (
            select(IngestionJob.embedding_model, IngestionJob.catalog_id)
            .join(KnowledgeDocument, IngestionJob.doc_id == KnowledgeDocument.id)
            .where(KnowledgeDocument.kb_id == kb_id, IngestionJob.catalog_id.is_not(None))
            .distinct()
        )
        return [(model, cid) for model, cid in (await self.session.execute(stmt)).all() if cid is not None]

    async def queue_reindex_for_model(self, model_id: str, catalog_id: UUID, *, user_id: int | None = None) -> int:
        """将最新成功入库任务使用指定向量模型的已就绪文档切回处理中并入队重建任务（与调用方共享同一事务）。"""
        user_filter = "AND d.user_id = :user_id" if user_id is not None else ""
        params: dict[str, object] = {"model_id": model_id, "catalog_id": catalog_id}
        if user_id is not None:
            params["user_id"] = user_id
        result = await self.session.execute(text(
            f"""
            WITH ready AS (
                SELECT d.id, d.kb_id, d.user_id, prior.chunking
                FROM knowledge.documents AS d
                JOIN LATERAL (
                    SELECT chunking, embedding_model FROM knowledge.ingestion_jobs
                    WHERE doc_id = d.id AND status = 'succeeded'
                    ORDER BY id DESC LIMIT 1
                ) AS prior ON true
                WHERE prior.embedding_model = :model_id
                  AND d.status = 'ready'
                  {user_filter}
                FOR UPDATE OF d
            ), reset AS (
                UPDATE knowledge.documents AS d
                SET status = 'processing', parent_chunks = 0, child_chunks = 0, updated_at = now()
                FROM ready WHERE d.id = ready.id
                RETURNING d.id, d.kb_id, d.user_id, ready.chunking
            ), jobs AS (
                INSERT INTO knowledge.ingestion_jobs (doc_id, user_id, chunking, embedding_model, reuse_parent_chunks, catalog_id)
                SELECT id, user_id, chunking, :model_id, true, :catalog_id FROM reset
                RETURNING id, doc_id
            )
            SELECT ready.user_id, jobs.id AS job_id, jobs.doc_id, ready.kb_id
            FROM jobs JOIN ready ON ready.id = jobs.doc_id
            """
        ), params)
        if hasattr(result, "all"):
            rows = list(result.all())
        else:
            rows = [(owner_id, None, None, None) for owner_id in result.scalars()]

        user_ids = [row[0] for row in rows]
        if rows and settings.rabbitmq.enabled:
            grouped: dict[tuple[int, str], tuple[list[int], list[str]]] = {}
            for owner_id, job_id, doc_id, kb_id in rows:
                kb_key = str(kb_id) if kb_id is not None else ""
                job_ids_list, doc_ids_list = grouped.setdefault((int(owner_id), kb_key), ([], []))
                if job_id is not None:
                    job_ids_list.append(int(job_id))
                if doc_id is not None:
                    doc_ids_list.append(str(doc_id))

            for (owner_id, kb_key), (job_ids_list, doc_ids_list) in grouped.items():
                first_job = job_ids_list[0] if job_ids_list else 0
                payload: dict[str, Any] = {
                    "job_ids": job_ids_list,
                    "doc_ids": doc_ids_list,
                    "kb_id": kb_key,
                    "user_id": owner_id,
                    "model_id": model_id,
                    "catalog_id": str(catalog_id),
                    "stage": "reindex",
                }
                if len(job_ids_list) == 1:
                    payload["job_id"] = job_ids_list[0]
                if len(doc_ids_list) == 1:
                    payload["doc_id"] = doc_ids_list[0]
                await enqueue_outbox_event(
                    self.session,
                    event_key=f"knowledge.ingest:reindex:{catalog_id}:{kb_key or owner_id}:{first_job}",
                    routing_key=ROUTING_KNOWLEDGE_INGEST_REQUESTED,
                    payload=payload,
                )

        if user_ids:
            await notify_ingestion_queued(self.session)
        for owner_id in set(user_ids):
            await notify_ingestion_change(self.session, owner_id)
        return len(user_ids)
