# 知识库文档生命周期子域服务：负责文件上传至 MinIO、分块建议、按文档选择向量模型入库、重试、启停与安全删除。

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from pathlib import Path
import tempfile
from uuid import UUID, uuid4

from fastapi import UploadFile

from app.common.schemas import OkResponse
from app.core.config import settings
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.mq import ROUTING_KNOWLEDGE_INGEST_REQUESTED, ROUTING_RESOURCE_CLEANUP_REQUESTED
from app.infra.object_storage import (
    get_object_storage,
    make_checkpoint_prefix,
    make_knowledge_object_key,
)
from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkingRecommendation, recommend_chunking
from app.modules.models.service import get_user_catalog

from .exceptions import DocumentParseError, KnowledgeBaseNotFoundError, KnowledgeDocumentNotFoundError
from .ingestion.parsers import validate_upload_supported
from .models import KnowledgeBase, KnowledgeDocument
from .repository import KnowledgeRepository
from .schemas import (
    DeleteDocumentRequest,
    IngestDocumentRequest,
    KnowledgeDocumentItem,
    RecommendChunkingRequest,
    RetryDocumentRequest,
    ToggleDocumentRequest,
)
from .vector_cleanup import delete_vectors_before_pg, resolve_vector_collections, to_doc_item, to_kb_config

logger = get_logger(__name__)


class KnowledgeDocumentService:
    """封装文档从上传至 MinIO、建议分块、入队入库、失败重试到启停与删除的完整生命周期。"""

    def __init__(
        self,
        repo: KnowledgeRepository,
        *,
        resolve_mineru_token: Callable[[int], Awaitable[str]],
    ) -> None:
        self.repo = repo
        self._resolve_mineru_token = resolve_mineru_token

    async def upload_document(
        self,
        user_id: int,
        kb_id: UUID,
        upload_file: UploadFile,
    ) -> KnowledgeDocumentItem:
        """原始文件先写入 MinIO（不持 FOR UPDATE 锁），再短事务落库并可选写入 Outbox，落库失败补偿删对象。"""
        kb = await self.repo.get_owned_kb(user_id, kb_id, lock=False)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        safe_name = Path(upload_file.filename or "untitled.txt").name
        file_type = validate_upload_supported(safe_name, require_parser=False)

        doc_id = uuid4()
        suffix = Path(safe_name).suffix.lower()
        object_key = make_knowledge_object_key(user_id, kb_id, doc_id, suffix)
        max_bytes = settings.rag.max_upload_size_bytes
        content_type = (upload_file.content_type or "application/octet-stream")[:120]

        def spool_upload(tmp_file: Path) -> int:
            written = 0
            with tmp_file.open("wb") as output:
                while chunk := upload_file.file.read(1024 * 1024):
                    written += len(chunk)
                    if written > max_bytes:
                        limit_mb = max(1, max_bytes // (1024 * 1024))
                        raise ApplicationError(
                            f"上传文件超过体积限制（最大 {limit_mb} MB）",
                            code="FILE_TOO_LARGE",
                            status_code=413,
                        )
                    output.write(chunk)
                return written

        storage_uri: str | None = None
        try:
            await upload_file.seek(0)
            with tempfile.TemporaryDirectory(prefix="kb_upload_") as tmp_dir:
                tmp_path = Path(tmp_dir) / f"{doc_id}{suffix}"
                size_bytes = await asyncio.to_thread(spool_upload, tmp_path)
                if not size_bytes:
                    raise DocumentParseError("上传文件为空")
                storage_uri = await get_object_storage().put_file(
                    object_key, tmp_path, content_type=content_type,
                )

            new_doc = KnowledgeDocument(
                id=doc_id,
                kb_id=kb_id,
                user_id=user_id,
                file_name=safe_name,
                file_type=file_type,
                size_bytes=size_bytes,
                storage_path=storage_uri,
                enabled=True,
                status="uploaded",
            )
            if settings.rabbitmq.enabled:
                outbox_event = (
                    f"knowledge.ingest:upload:{doc_id}",
                    ROUTING_KNOWLEDGE_INGEST_REQUESTED,
                    {
                        "doc_id": str(doc_id),
                        "kb_id": str(kb_id),
                        "user_id": user_id,
                        "stage": "uploaded",
                    },
                )
                doc = await self.repo.create_document(new_doc, outbox_event=outbox_event)
            else:
                doc = await self.repo.create_document(new_doc)
        except Exception:
            if storage_uri is not None:
                await get_object_storage().delete_object(storage_uri)
            raise

        return to_doc_item(doc)

    async def recommend_document_chunking(
        self, user_id: int, request: RecommendChunkingRequest,
    ) -> ChunkingRecommendation:
        doc = await self.repo.get_owned_doc(user_id, request.doc_id)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        if doc.status != "uploaded":
            raise ConflictError("请为待入库的文档生成建议", code="DOCUMENT_NOT_UPLOADED")
        kb = await self.repo.get_owned_kb(user_id, doc.kb_id)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        storage_path = doc.storage_path
        file_type, size_bytes = doc.file_type, doc.size_bytes
        defaults = to_kb_config(kb).chunking()
        await self.repo.session.rollback()
        await get_user_catalog(user_id)
        try:
            async with get_object_storage().open_local_copy(storage_path) as source:
                return await recommend_chunking(
                    source, user_id=user_id, file_type=file_type, size_bytes=size_bytes, defaults=defaults,
                )
        except FileNotFoundError:
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING") from None

    async def _lock_document_for_queue(self, user_id: int, doc_id: UUID) -> tuple[KnowledgeBase, KnowledgeDocument]:
        doc = await self.repo.get_owned_doc(user_id, doc_id)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        kb = await self.repo.get_owned_kb(user_id, doc.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()
        doc = await self.repo.get_owned_doc(user_id, doc_id, lock=True)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        return kb, doc

    async def _validate_ingestion_source(self, user_id: int, doc: KnowledgeDocument) -> None:
        if not await get_object_storage().exists(doc.storage_path):
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING")
        token = await self._resolve_mineru_token(user_id)
        validate_upload_supported(doc.file_name, mineru_token=token)

    @staticmethod
    async def _resolve_embedding_model(
        user_id: int,
        kb: KnowledgeBase,
        *,
        requested: str | None = None,
        previous_model: str | None = None,
    ) -> str:
        """在入库/重试入队前解析并校验可用向量模型，避免排队后才在后台失败。"""
        catalog = await get_user_catalog(user_id)
        available = set(catalog.list_embeddings())
        if requested is not None and requested.strip():
            chosen = requested.strip()
            if chosen not in available:
                raise ApplicationError(
                    f"向量模型 {chosen!r} 未加载或不可用，请选择其他可用向量模型",
                    code="INVALID_ROLE_MODEL",
                    status_code=422,
                )
            return chosen

        for candidate in (kb.embedding_model, previous_model, catalog.list_roles().get("embedding", "")):
            if candidate and candidate in available:
                return candidate
        raise ApplicationError(
            "请先在模型控制台配置或在入库弹窗中选择可用的向量模型",
            code="MODEL_ROLE_UNAVAILABLE",
            status_code=422,
        )

    async def ingest_document(self, user_id: int, request: IngestDocumentRequest) -> KnowledgeDocumentItem:
        kb, doc = await self._lock_document_for_queue(user_id, request.doc_id)
        if doc.status != "uploaded":
            job = await self.repo.latest_job(doc.id)
            if doc.status in {"processing", "ready"} and (
                request.chunking is None or (
                    job is not None and ChunkingConfig.model_validate(job.chunking) == request.chunking
                )
            ):
                return to_doc_item(doc, job)
            raise ConflictError("文档已提交入库，已确认的分块策略不能更改", code="DOCUMENT_NOT_UPLOADED")

        await self._validate_ingestion_source(user_id, doc)
        embedding_model = await self._resolve_embedding_model(user_id, kb, requested=request.embedding_model)
        chunking = request.chunking or to_kb_config(kb).chunking()
        job = await self.repo.queue_document(doc, chunking.model_dump(), embedding_model)
        return to_doc_item(doc, job)

    async def retry_document(self, user_id: int, request: RetryDocumentRequest) -> KnowledgeDocumentItem:
        kb, doc = await self._lock_document_for_queue(user_id, request.doc_id)
        if doc.status != "failed":
            raise ConflictError("只有入库失败的文档可以重试", code="DOCUMENT_NOT_FAILED")
        previous = await self.repo.latest_job(doc.id)
        if previous is None:
            raise RuntimeError("失败的文档缺少入库任务记录")
        if not previous.reuse_parent_chunks:
            await self._validate_ingestion_source(user_id, doc)
        embedding_model = await self._resolve_embedding_model(
            user_id, kb, requested=request.embedding_model, previous_model=previous.embedding_model,
        )
        job = await self.repo.queue_document(
            doc, previous.chunking, embedding_model, reuse_parent_chunks=previous.reuse_parent_chunks,
        )
        return to_doc_item(doc, job)

    async def toggle_document(self, user_id: int, request: ToggleDocumentRequest) -> KnowledgeDocumentItem:
        doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        job = await self.repo.latest_job(doc.id)
        updated = await self.repo.set_document_enabled(doc, request.enabled)
        logger.info("切换文档启用状态", user_id=user_id, doc_id=str(updated.id), enabled=updated.enabled)
        return to_doc_item(updated, job)

    async def delete_document(self, user_id: int, request: DeleteDocumentRequest) -> OkResponse:
        # 1. 无锁预检，严禁在持有 FOR UPDATE 行锁期间执行 Milvus / MinIO 外部 I/O。
        doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=False)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        if doc.status == "processing":
            raise ConflictError("文档仍在等待或执行入库", code="DOCUMENT_INGESTION_ACTIVE")

        doc_id = doc.id
        storage_path = doc.storage_path
        job = await self.repo.latest_job(doc_id)
        generations = await self.repo.list_vector_generations_for_doc(doc_id)
        model_name = job.embedding_model if job is not None else (generations[-1][0] if generations else "")

        if settings.rabbitmq.enabled:
            # 2a. 开启 RabbitMQ 时：无锁解析集合名 → 短事务加锁删库 + 写入 Outbox 清理事件立即提交。
            collections = (
                await resolve_vector_collections(user_id, model_name, generations=generations)
                if (job is not None or generations)
                else []
            )
            locked_doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)
            if locked_doc is None:
                raise KnowledgeDocumentNotFoundError()
            if locked_doc.status == "processing":
                raise ConflictError("文档仍在等待或执行入库", code="DOCUMENT_INGESTION_ACTIVE")

            outbox_event = (
                f"resource.cleanup:doc:{doc_id}",
                ROUTING_RESOURCE_CLEANUP_REQUESTED,
                {
                    "resource": "document",
                    "user_id": user_id,
                    "doc_ids": [str(doc_id)],
                    "milvus_collection": collections[0] if collections else "",
                    "milvus_collections": collections,
                    "milvus_expr": f'doc_id == "{doc_id}"',
                    "minio_uris": [storage_path] if storage_path else [],
                    "minio_prefixes": [make_checkpoint_prefix(doc_id)],
                },
            )
            await self.repo.delete_document(locked_doc, outbox_event=outbox_event)
            logger.info("删除知识库文档已提交并入队异步清理", user_id=user_id, doc_id=str(doc_id))
            return OkResponse()

        # 2b. 未开启 RabbitMQ 时：在无锁状态下先清理 Milvus，再短事务加锁删库，提交释放锁后再清理 MinIO。
        if job is not None or generations:
            await delete_vectors_before_pg(
                user_id,
                model_name,
                f'doc_id == "{doc_id}"',
                resource="文档",
                resource_id=str(doc_id),
                generations=generations,
            )
        locked_doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)
        if locked_doc is None:
            raise KnowledgeDocumentNotFoundError()
        if locked_doc.status == "processing":
            raise ConflictError("文档仍在等待或执行入库", code="DOCUMENT_INGESTION_ACTIVE")
        await self.repo.delete_document(locked_doc)

        store = get_object_storage()
        await store.delete_object(storage_path)
        await store.delete_prefix(make_checkpoint_prefix(doc_id))
        logger.info("删除知识库文档完成", user_id=user_id, doc_id=str(doc_id))
        return OkResponse()
