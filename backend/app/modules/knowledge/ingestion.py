import asyncio
from functools import partial
import shutil
from pathlib import Path
from threading import Event
from uuid import UUID

from anyio import from_thread
from sqlalchemy import text

from app.core.logging import get_logger
from app.infra.database import engine, open_session
from app.infra.milvus import get_embedding_store
from app.rag.embedding_index import EMBEDDING_INDEX_MODEL, indexed_embedding_model
from app.rag import DocumentParseError, ParentChildSplitter, parse_document_to_markdown
from app.rag.parse_checkpoint import ParseCheckpoint, ParsePaused

from .models import KnowledgeBase, KnowledgeDocument
from .notifications import notify_ingestion_change
from .repository import KnowledgeRepository
from .schemas import KnowledgeRetrievalConfig

logger = get_logger(__name__)
_MIGRATION_LOCK = 46391201
_WORKER_LOCK = 46391202
_INDEX_BATCH_SIZE = 200


async def ensure_ingestion_schema() -> None:
    """为已初始化的本地 PostgreSQL 数据卷补齐队列字段。"""
    async with engine.begin() as connection:
        await connection.execute(text("SELECT pg_advisory_xact_lock(:key)"), {"key": _MIGRATION_LOCK})
        await connection.execute(text("""
            ALTER TABLE knowledge_documents
                ADD COLUMN IF NOT EXISTS ingest_config jsonb,
                ADD COLUMN IF NOT EXISTS ingest_stage varchar(20)
        """))
        await connection.execute(text("""
            CREATE INDEX IF NOT EXISTS idx_kb_docs_pending
                ON knowledge_documents(created_at, id) WHERE status = 'processing'
        """))


async def _set_stage(doc_id: UUID, stage: str) -> bool:
    async with open_session() as session:
        doc = await session.get(KnowledgeDocument, doc_id)
        if doc is None:
            logger.warning("文档在入库阶段切换前已被删除", doc_id=str(doc_id), stage=stage)
            return False
        doc.ingest_stage = stage
        await notify_ingestion_change(session, doc.user_id)
        await session.commit()
        return True


async def _publish_progress(user_id: int) -> None:
    try:
        async with open_session() as session:
            await notify_ingestion_change(session, user_id)
            await session.commit()
    except Exception:
        logger.exception("发布文档页数进度失败", user_id=user_id)


async def _index_document(doc: KnowledgeDocument, stop: Event) -> None:
    source = Path(doc.storage_path)
    checkpoint = ParseCheckpoint(source, stop, partial(from_thread.run, _publish_progress, doc.user_id))
    doc_id = doc.id
    vector_filter = f'doc_id == "{doc_id}"'
    store = None
    try:
        checkpoint.check_stop()
        config = KnowledgeRetrievalConfig.model_validate(doc.ingest_config)
        if not await _set_stage(doc_id, "parsing"):
            return
        markdown = await asyncio.to_thread(checkpoint.load_markdown)
        if markdown is None:
            markdown = await parse_document_to_markdown(source, checkpoint=checkpoint)
            await asyncio.to_thread(checkpoint.save_markdown, markdown)
        checkpoint.check_stop()
        if not await _set_stage(doc_id, "indexing"):
            return
        parents, children = await asyncio.to_thread(
            ParentChildSplitter.split,
            markdown,
            user_id=doc.user_id,
            kb_id=doc.kb_id,
            doc_id=doc_id,
            file_name=doc.file_name,
            chunk_strategy=config.chunk_strategy,
            child_chunk_size=config.child_chunk_size,
            child_chunk_overlap=config.child_chunk_overlap,
        )
        if not children:
            raise DocumentParseError("文档没有可入库的正文切片")

        store = await get_embedding_store(indexed_embedding_model(doc.ingest_config))
        await store.delete_by_expr(vector_filter)
        for start in range(0, len(children), _INDEX_BATCH_SIZE):
            checkpoint.check_stop()
            await store.add_documents(children[start:start + _INDEX_BATCH_SIZE])

        async with open_session() as session:
            kb = await session.get(KnowledgeBase, doc.kb_id)
            current = await session.get(KnowledgeDocument, doc_id)
            if kb is None or current is None:
                logger.warning("入库完成回写时知识库或文档已不存在，清理孤儿向量", doc_id=str(doc_id))
                await store.delete_by_expr(vector_filter)
                return
            await KnowledgeRepository(session).mark_document_ready(
                doc=current, kb=kb, parent_chunks=parents, child_count=len(children),
            )
    except ParsePaused:
        await _set_stage(doc_id, "queued")
        return
    except Exception as exc:
        logger.exception("后台文档入库失败", doc_id=str(doc_id))
        if store is not None:
            try:
                await store.delete_by_expr(vector_filter)
            except Exception:
                logger.exception("清理未完成的文档向量失败", doc_id=str(doc_id))
        async with open_session() as session:
            current = await session.get(KnowledgeDocument, doc_id)
            if current is not None and current.status == "processing":
                await KnowledgeRepository(session).mark_document_failed(current, str(exc))
        return
    await asyncio.to_thread(shutil.rmtree, checkpoint.path, ignore_errors=True)


async def _process_next(stop: Event) -> bool:
    # 使用独立连接持有会话锁，OCR 期间无需持有数据库事务。
    async with engine.connect() as connection:
        acquired = await connection.scalar(
            text("SELECT pg_try_advisory_lock(:key)"), {"key": _WORKER_LOCK},
        )
        await connection.commit()
        if not acquired:
            return False
        try:
            async with open_session() as session:
                doc = await KnowledgeRepository(session).next_pending_document()
                if doc is None:
                    return False
                if not doc.ingest_config or EMBEDDING_INDEX_MODEL not in doc.ingest_config:
                    kb = await session.get(KnowledgeBase, doc.kb_id)
                    if kb is None:
                        await KnowledgeRepository(session).mark_document_failed(doc, "所属知识库已不存在")
                        return True
                    model_name = indexed_embedding_model(kb.config)
                    doc.ingest_config = {
                        **(doc.ingest_config or kb.config),
                        "embedding_model": model_name,
                        EMBEDDING_INDEX_MODEL: model_name,
                    }
                    await session.commit()
                session.expunge(doc)
            await _index_document(doc, stop)
            return True
        finally:
            try:
                await connection.execute(text("SELECT pg_advisory_unlock(:key)"), {"key": _WORKER_LOCK})
                await connection.commit()
            except BaseException:
                await connection.invalidate()
                raise


async def run_ingestion_worker(stop: Event) -> None:
    while not stop.is_set():
        try:
            if await _process_next(stop):
                continue
        except Exception:
            logger.exception("入库队列轮询失败")
        await asyncio.sleep(1)
