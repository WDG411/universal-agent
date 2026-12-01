# 在后台消费用户已确认的入库任务。解析产物保留到成功，向量写完后才将父块和就绪状态发布。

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
from app.modules.knowledge.index import EMBEDDING_INDEX_MODEL, indexed_embedding_model
from ..exceptions import DocumentParseError
from .splitter import ParentChildSplitter
from .parsers import parse_document_to_markdown
from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint, ParsePaused

from ..models import KnowledgeBase, KnowledgeDocument
from ..notifications import notify_ingestion_change
from ..repository import KnowledgeRepository
from ..schemas import KnowledgeRetrievalConfig

logger = get_logger(__name__)
_MIGRATION_LOCK = 46391201
_WORKER_LOCK = 46391202
_INDEX_BATCH_SIZE = 200


# 在事务级迁移锁下补齐旧数据卷的队列字段、索引和状态约束。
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
            DO $$
            BEGIN
                IF NOT EXISTS (
                    SELECT 1 FROM pg_constraint
                    WHERE conrelid = 'knowledge_documents'::regclass
                      AND conname = 'chk_kb_docs_status'
                      AND position('uploaded' in pg_get_constraintdef(oid)) > 0
                ) THEN
                    ALTER TABLE knowledge_documents
                        DROP CONSTRAINT IF EXISTS chk_kb_docs_status;
                    ALTER TABLE knowledge_documents
                        ADD CONSTRAINT chk_kb_docs_status
                        CHECK (status IN ('uploaded', 'processing', 'ready', 'failed'));
                    ALTER TABLE knowledge_documents
                        ALTER COLUMN status SET DEFAULT 'uploaded';
                END IF;
            END $$;
        """))
        await connection.execute(text("""
            CREATE INDEX IF NOT EXISTS idx_kb_docs_pending
                ON knowledge_documents(created_at, id) WHERE status = 'processing'
        """))


# 在短事务中更新解析或索引阶段，提交后唤醒拥有该文档的前端订阅。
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


# 同步发布已完成页批次的变更信号。进度计算仍以持久文件为准。
async def _publish_progress(user_id: int) -> None:
    try:
        async with open_session() as session:
            await notify_ingestion_change(session, user_id)
            await session.commit()
    except Exception:
        logger.exception("发布文档页数进度失败", user_id=user_id)


# 复用检查点正文或解析源文件，按指定模型批量建索引，然后回写父块和文档状态。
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
        # 先检查完整正文缓存。解析和索引之间出错时，可以从切块阶段重试，省去重复 OCR。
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

        # 按入队时锁定的模型打开索引。先删除同一文档遗留的向量，防止重试后出现重复片段。
        store = await get_embedding_store(indexed_embedding_model(doc.ingest_config))
        await store.delete_by_expr(vector_filter)
        # 分批控制单次向量化请求的大小，并在每批开始前检查停机信号。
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
            # 父块、片段计数和 ready 状态一起提交。检索使用数据库的 ready 状态校验向量命中。
            await KnowledgeRepository(session).mark_document_ready(
                doc=current, kb=kb, parent_chunks=parents, child_count=len(children),
            )
    # 主动暂停后保留解析检查点，下次继续。若暂停发生在索引阶段，下次写入前会清理半成品向量。
    except ParsePaused:
        await _set_stage(doc_id, "queued")
        return
    except Exception as exc:
        logger.exception("后台文档入库失败", doc_id=str(doc_id))
        # 失败后尽量清理已写入的向量。清理失败仍继续尝试记录原始失败原因。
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
    # 正常完成后丢弃解析缓存。异常或暂停路径保留缓存，供重试使用。
    await asyncio.to_thread(shutil.rmtree, checkpoint.path, ignore_errors=True)


# 仅选取 processing 记录。会话级 advisory lock 防止其他 Worker 并发消费同一队列。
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
                # 兼容旧版排队记录。通过当前知识库绑定补齐索引模型，再持久化这次任务使用的配置。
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
                # 如果无法确认会话锁已经释放，作废连接，避免它回到连接池后仍持有锁。
                await connection.invalidate()
                raise


# 持续尝试领取任务，无任务时短暂等待；停机让当前任务在安全边界暂停。
async def run_ingestion_worker(stop: Event) -> None:
    while not stop.is_set():
        try:
            if await _process_next(stop):
                continue
        except Exception:
            logger.exception("入库队列轮询失败")
        await asyncio.sleep(1)
