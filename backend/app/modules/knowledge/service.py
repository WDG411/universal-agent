# 知识库应用服务门面（Facade）：协调知识库 CRUD、个人 MinerU 设置与混合检索，文档生命周期委派至 KnowledgeDocumentService。

from __future__ import annotations

import asyncio
from uuid import UUID

from fastapi import UploadFile
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.config import settings
from app.core.crypto import decrypt_key, encrypt_key
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.mq import ROUTING_RESOURCE_CLEANUP_REQUESTED
from app.infra.object_storage import get_object_storage, make_checkpoint_prefix
from app.modules.knowledge.ingestion.chunking import ChunkingRecommendation
from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint
from app.modules.models.service import get_user_catalog

from .document_service import KnowledgeDocumentService
from .exceptions import KnowledgeBaseNotFoundError
from .models import IngestionJob, KnowledgeDocument
from .repository import KnowledgeRepository
from .retrieval.retriever import HybridParentRetriever
from .schemas import (
    CreateKnowledgeBaseRequest,
    DeleteDocumentRequest,
    DeleteKnowledgeBaseRequest,
    IngestDocumentRequest,
    KnowledgeBaseItem,
    KnowledgeDocumentItem,
    KnowledgeRetrievalConfig,
    KnowledgeSettingsResponse,
    RecommendChunkingRequest,
    RetrievedChunkItem,
    RetrievePreviewRequest,
    RetryDocumentRequest,
    ToggleDocumentRequest,
    UpdateKnowledgeBaseRequest,
    UpdateKnowledgeConfigRequest,
    UpdateKnowledgeSettingsRequest,
)
from .vector_cleanup import delete_vectors_before_pg, resolve_vector_collections, to_doc_item, to_kb_config, to_kb_item

logger = get_logger(__name__)
_STORAGE_CONCURRENCY = 8


class KnowledgeService:
    """知识库应用服务门面：对外保持稳定入口，内部组合文档生命周期子域服务与向量清理协作者。"""

    def __init__(self, session: AsyncSession, retriever: HybridParentRetriever | None = None) -> None:
        self.repo = KnowledgeRepository(session)
        self.retriever = retriever if retriever is not None else HybridParentRetriever()
        self.documents = KnowledgeDocumentService(self.repo, resolve_mineru_token=self.resolve_mineru_token)

    _kb_config = staticmethod(to_kb_config)
    _to_doc_item = staticmethod(to_doc_item)
    _to_kb_item = staticmethod(to_kb_item)
    _delete_vectors_before_pg = staticmethod(delete_vectors_before_pg)

    # 知识库元信息与检索配置
    async def list_knowledge_bases(self, user_id: int) -> list[KnowledgeBaseItem]:
        """获取当前用户的全部知识库及其下属文档列表。"""
        kbs = await self.repo.list_kbs_by_user(user_id)
        docs = await self.repo.list_documents_with_jobs(user_id)

        docs_by_kb: dict[UUID, list[tuple[KnowledgeDocument, IngestionJob | None]]] = {}
        for doc, job in docs:
            docs_by_kb.setdefault(doc.kb_id, []).append((doc, job))

        items = [to_kb_item(kb, docs_by_kb.get(kb.id, [])) for kb in kbs]
        active_docs = [
            (doc.id, doc.storage_path)
            for doc, _ in docs
            if doc.status in {"processing", "failed"}
        ]
        if active_docs:
            sem = asyncio.Semaphore(_STORAGE_CONCURRENCY)

            async def _fetch_progress(doc_id: UUID, storage_path: str) -> tuple[UUID, tuple[int, int]]:
                async with sem:
                    result = await asyncio.to_thread(
                        ParseCheckpoint.for_document(doc_id, storage_path).progress
                    )
                    return doc_id, result

            progress_pairs = await asyncio.gather(
                *(_fetch_progress(doc_id, storage_path) for doc_id, storage_path in active_docs)
            )
            progress = dict(progress_pairs)
            for item in items:
                for doc in item.documents:
                    if doc.doc_id in progress:
                        doc.pages_done, doc.pages_total = progress[doc.doc_id]
        return items

    async def create_knowledge_base(
        self,
        user_id: int,
        request: CreateKnowledgeBaseRequest,
    ) -> KnowledgeBaseItem:
        """创建纯容器知识库，不读取也不自动填入任何向量或精排模型。"""
        defaults = KnowledgeRetrievalConfig(
            embedding_model="",
            rerank_model="",
            rerank_enabled=False,
        )
        kb = await self.repo.create_kb(
            user_id=user_id,
            name=request.name.strip(),
            description=request.description.strip(),
            config=defaults.model_dump(exclude={"embedding_model"}),
            embedding_model="",
        )
        logger.info("创建知识库", user_id=user_id, kb_id=str(kb.id), name=kb.name)
        return to_kb_item(kb, [])

    async def update_knowledge_base(
        self,
        user_id: int,
        request: UpdateKnowledgeBaseRequest,
    ) -> KnowledgeBaseItem:
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()
        updated = await self.repo.update_kb_meta(
            kb,
            name=request.name.strip(),
            description=request.description.strip(),
        )
        docs = await self.repo.list_documents_with_jobs(user_id, updated.id)
        logger.info("更新知识库信息", user_id=user_id, kb_id=str(updated.id), name=updated.name)
        return to_kb_item(updated, docs)

    async def update_config(
        self,
        user_id: int,
        request: UpdateKnowledgeConfigRequest,
    ) -> KnowledgeBaseItem:
        """更新知识库默认分块、向量与检索偏好；切换默认向量模型不影响已入库文档的既有索引。"""
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        catalog = await get_user_catalog(user_id)
        embedding_model = request.config.embedding_model.strip()
        if embedding_model and embedding_model != kb.embedding_model and embedding_model not in catalog.list_embeddings():
            raise ApplicationError(
                f"向量模型 {embedding_model!r} 未加载或不可用", code="INVALID_ROLE_MODEL", status_code=422,
            )
        if (
            (request.config.rerank_enabled or request.config.rerank_model)
            and request.config.rerank_model not in catalog.list_rerankers()
        ):
            raise ApplicationError(
                f"精排模型 '{request.config.rerank_model}' 未加载或不可用",
                code="RERANK_MODEL_NOT_FOUND",
                status_code=422,
            )
        updated = await self.repo.update_kb_config(
            kb, request.config.model_dump(exclude={"embedding_model"}), embedding_model,
        )
        docs = await self.repo.list_documents_with_jobs(user_id, updated.id)
        logger.info("更新知识库检索配置", user_id=user_id, kb_id=str(updated.id))
        return to_kb_item(updated, docs)

    async def delete_knowledge_base(
        self,
        user_id: int,
        request: DeleteKnowledgeBaseRequest,
    ) -> OkResponse:
        # 1. 无锁预检，严禁在持有 FOR UPDATE 行锁期间执行 Milvus / MinIO 外部 I/O。
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=False)
        if kb is None:
            raise KnowledgeBaseNotFoundError()
        docs = await self.repo.list_docs_by_kb(kb.id)
        if any(doc.status == "processing" for doc in docs):
            raise ConflictError("知识库仍有待入库的文档", code="DOCUMENT_INGESTION_ACTIVE")

        kb_id = kb.id
        model_name = kb.embedding_model
        doc_ids = [doc.id for doc in docs]
        generations = await self.repo.list_vector_generations_for_kb(kb_id)
        needs_vector_cleanup = bool(generations or any(doc.status == "ready" for doc in docs))

        if settings.rabbitmq.enabled:
            collections = (
                await resolve_vector_collections(user_id, model_name, generations=generations)
                if needs_vector_cleanup
                else []
            )
            locked_kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
            if locked_kb is None:
                raise KnowledgeBaseNotFoundError()
            locked_docs = await self.repo.list_docs_by_kb(locked_kb.id)
            if any(doc.status == "processing" for doc in locked_docs):
                raise ConflictError("知识库仍有待入库的文档", code="DOCUMENT_INGESTION_ACTIVE")

            minio_uris = [doc.storage_path for doc in locked_docs if getattr(doc, "storage_path", None)]
            minio_prefixes = [f"{user_id}/{kb_id}/", *(make_checkpoint_prefix(doc.id) for doc in locked_docs)]
            outbox_event = (
                f"resource.cleanup:kb:{kb_id}",
                ROUTING_RESOURCE_CLEANUP_REQUESTED,
                {
                    "resource": "knowledge_base",
                    "user_id": user_id,
                    "kb_id": str(kb_id),
                    "doc_ids": [str(doc.id) for doc in locked_docs],
                    "milvus_collection": collections[0] if collections else "",
                    "milvus_collections": collections,
                    "milvus_expr": f'kb_id == "{kb_id}"',
                    "minio_uris": minio_uris,
                    "minio_prefixes": minio_prefixes,
                },
            )
            await self.repo.delete_kb(locked_kb, outbox_event=outbox_event)
            logger.info("删除知识库已提交并入队异步清理", user_id=user_id, kb_id=str(kb_id))
            return OkResponse()

        # 未开启 RabbitMQ 时：无锁清理 Milvus → 短事务加锁并复检活跃入库 → 删库提交 → 锁释放后并发清理 MinIO。
        if needs_vector_cleanup:
            await delete_vectors_before_pg(
                user_id,
                model_name,
                f'kb_id == "{kb_id}"',
                resource="知识库",
                resource_id=str(kb_id),
                generations=generations,
            )
        locked_kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
        if locked_kb is None:
            raise KnowledgeBaseNotFoundError()
        locked_docs = await self.repo.list_docs_by_kb(locked_kb.id)
        if any(doc.status == "processing" for doc in locked_docs):
            raise ConflictError("知识库仍有待入库的文档", code="DOCUMENT_INGESTION_ACTIVE")
        doc_ids = [doc.id for doc in locked_docs]
        await self.repo.delete_kb(locked_kb)

        store = get_object_storage()
        prefixes = [f"{user_id}/{kb_id}/", *(make_checkpoint_prefix(doc_id) for doc_id in doc_ids)]
        sem = asyncio.Semaphore(_STORAGE_CONCURRENCY)

        async def _delete_prefix(prefix: str) -> None:
            async with sem:
                await store.delete_prefix(prefix)

        await asyncio.gather(*(_delete_prefix(prefix) for prefix in prefixes))

        logger.info("删除知识库完成", user_id=user_id, kb_id=str(kb_id))
        return OkResponse()

    # 用户级解析配置（MinerU Token）
    async def resolve_mineru_token(self, user_id: int) -> str:
        """仅读取当前账号加密保存的 MinerU Token，服务端不提供公共凭证回退。"""
        record = await self.repo.get_user_settings(user_id)
        if record is not None and record.mineru_token_ciphertext:
            return decrypt_key(record.mineru_token_ciphertext).strip()
        return ""

    async def get_settings(self, user_id: int) -> KnowledgeSettingsResponse:
        """读取当前账号的知识库解析配置并向本人回显个人 MinerU Token。"""
        record = await self.repo.get_user_settings(user_id)
        personal_token = (
            decrypt_key(record.mineru_token_ciphertext).strip()
            if record is not None and record.mineru_token_ciphertext
            else ""
        )
        return KnowledgeSettingsResponse(
            has_mineru_token=bool(personal_token),
            mineru_token=personal_token or None,
            updated_at=record.updated_at if record is not None else None,
        )

    async def update_settings(
        self, user_id: int, request: UpdateKnowledgeSettingsRequest,
    ) -> KnowledgeSettingsResponse:
        """加密保存或清除当前账号的 MinerU Token。"""
        cleaned = request.mineru_token.strip()
        ciphertext = encrypt_key(cleaned) if cleaned else None
        record = await self.repo.save_mineru_token(user_id, ciphertext)
        logger.info("更新用户 MinerU Token 配置", user_id=user_id, configured=bool(cleaned))
        return KnowledgeSettingsResponse(
            has_mineru_token=bool(cleaned),
            mineru_token=cleaned or None,
            updated_at=record.updated_at,
        )

    # 文档生命周期委派至 KnowledgeDocumentService
    async def upload_document(self, user_id: int, kb_id: UUID, upload_file: UploadFile) -> KnowledgeDocumentItem:
        return await self.documents.upload_document(user_id, kb_id, upload_file)

    async def recommend_document_chunking(
        self, user_id: int, request: RecommendChunkingRequest,
    ) -> ChunkingRecommendation:
        return await self.documents.recommend_document_chunking(user_id, request)

    async def ingest_document(self, user_id: int, request: IngestDocumentRequest) -> KnowledgeDocumentItem:
        return await self.documents.ingest_document(user_id, request)

    async def retry_document(self, user_id: int, request: RetryDocumentRequest) -> KnowledgeDocumentItem:
        return await self.documents.retry_document(user_id, request)

    async def toggle_document(self, user_id: int, request: ToggleDocumentRequest) -> KnowledgeDocumentItem:
        return await self.documents.toggle_document(user_id, request)

    async def delete_document(self, user_id: int, request: DeleteDocumentRequest) -> OkResponse:
        return await self.documents.delete_document(user_id, request)

    # 在线混合检索与召回测试
    async def retrieve_preview(
        self,
        user_id: int,
        request: RetrievePreviewRequest,
    ) -> list[RetrievedChunkItem]:
        """在线召回测试：强制过滤归属知识库并复用 Agent 同一套 HybridParentRetriever"""
        owned_kbs = await self.repo.list_owned_kbs_by_ids(user_id, request.kb_ids)
        if not owned_kbs:
            raise KnowledgeBaseNotFoundError()

        chunks = await self.retriever.retrieve(
            user_id=user_id,
            query=request.query,
            kb_ids=[kb.id for kb in owned_kbs],
            top_k=request.top_k,
        )
        return [
            RetrievedChunkItem(
                parent_id=chunk.parent_id,
                kb_id=chunk.kb_id,
                doc_id=chunk.doc_id,
                file_name=chunk.file_name,
                section_path=chunk.section_path,
                content=chunk.content,
                score=chunk.score,
            )
            for chunk in chunks
        ]
