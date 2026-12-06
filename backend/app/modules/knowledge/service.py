# 知识库应用服务门面（Facade）：协调知识库 CRUD、个人 MinerU 设置与混合检索，文档生命周期委派至 KnowledgeDocumentService。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio  # 使用 Python 异步任务与事件循环。
from pathlib import Path  # 以结构化路径访问本地存储。
import shutil  # 引入 shutil，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from fastapi import UploadFile  # 引入 UploadFile，供下文使用。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.common.schemas import OkResponse  # 引入 OkResponse，供下文使用。
from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.crypto import decrypt_key, encrypt_key
from app.core.exceptions import ApplicationError, ConflictError  # 引入供本文件共用的 ApplicationError、ConflictError。
from app.core.logging import get_logger  # 获取结构化日志器。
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
from .vector_cleanup import delete_vectors_before_pg, to_doc_item, to_kb_config, to_kb_item

logger = get_logger(__name__)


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
        """获取当前用户的全部知识库及其下属文档列表"""
        kbs = await self.repo.list_kbs_by_user(user_id)
        docs = await self.repo.list_documents_with_jobs(user_id)

        docs_by_kb: dict[UUID, list[tuple[KnowledgeDocument, IngestionJob | None]]] = {}
        for doc, job in docs:
            docs_by_kb.setdefault(doc.kb_id, []).append((doc, job))

        items = [to_kb_item(kb, docs_by_kb.get(kb.id, [])) for kb in kbs]
        paths = {doc.id: Path(doc.storage_path) for doc, _ in docs if doc.status in {"processing", "failed"}}
        progress = await asyncio.to_thread(
            lambda: {doc_id: ParseCheckpoint(path).progress() for doc_id, path in paths.items()}
        )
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
        catalog = await get_user_catalog(user_id)
        embedding_model = catalog.list_roles().get("embedding")
        if embedding_model is None or embedding_model not in catalog.list_embeddings():
            raise ApplicationError("请先配置可用的默认向量模型", code="MODEL_ROLE_UNAVAILABLE", status_code=422)
        rerank_model = catalog.list_roles().get("rerank", "")
        defaults = KnowledgeRetrievalConfig(
            embedding_model=embedding_model,
            rerank_model=rerank_model,
            rerank_enabled=rerank_model in catalog.list_rerankers(),
        )
        kb = await self.repo.create_kb(
            user_id=user_id,
            name=request.name.strip(),
            description=request.description.strip(),
            config=defaults.model_dump(exclude={"embedding_model"}),
            embedding_model=defaults.embedding_model,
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
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        catalog = await get_user_catalog(user_id)
        embedding_model = request.config.embedding_model
        if embedding_model != kb.embedding_model:
            if embedding_model not in catalog.list_embeddings():
                raise ApplicationError(
                    f"向量模型 {embedding_model!r} 未加载或不可用", code="INVALID_ROLE_MODEL", status_code=422,
                )
            if any(doc.status != "uploaded" for doc in await self.repo.list_docs_by_kb(kb.id)):
                raise ConflictError("已有文档的知识库更换向量模型需要重建索引", code="EMBEDDING_INDEX_CONFLICT")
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
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()
        docs = await self.repo.list_docs_by_kb(kb.id)
        if any(doc.status == "processing" for doc in docs):
            raise ConflictError("知识库仍有待入库的文档", code="DOCUMENT_INGESTION_ACTIVE")

        kb_id = kb.id
        model_name = kb.embedding_model
        generations = await self.repo.list_vector_generations_for_kb(kb_id)
        if generations or any(doc.status == "ready" for doc in docs):
            await delete_vectors_before_pg(
                user_id,
                model_name,
                f'kb_id == "{kb_id}"',
                resource="知识库",
                resource_id=str(kb_id),
                generations=generations,
            )
        await self.repo.delete_kb(kb)

        kb_dir = settings.rag.storage_path / str(user_id) / str(kb_id)
        if kb_dir.exists():
            await asyncio.to_thread(shutil.rmtree, kb_dir, ignore_errors=True)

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
        return KnowledgeSettingsResponse(
            has_mineru_token=bool(cleaned),
            mineru_token=cleaned or None,
            updated_at=record.updated_at,
        )

    # 文档生命周期子域委派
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

    # 显式混合检索预览
    async def retrieve_preview(
        self,
        user_id: int,
        request: RetrievePreviewRequest,
    ) -> list[RetrievedChunkItem]:
        """校验知识库归属权后，使用与 Agent 一致的检索配置。"""
        unique_kb_ids = list(dict.fromkeys(request.kb_ids))
        owned_kbs = await self.repo.list_owned_kbs_by_ids(user_id, unique_kb_ids)
        if len(owned_kbs) != len(unique_kb_ids):
            raise KnowledgeBaseNotFoundError()

        primary = next(kb for kb in owned_kbs if kb.id == unique_kb_ids[0])
        primary_cfg = to_kb_config(primary)
        chunks = await self.retriever.retrieve(
            user_id=user_id,
            query=request.query.strip(),
            kb_ids=unique_kb_ids,
            top_k=request.top_k or primary_cfg.top_k,
            hybrid_bm25=primary_cfg.hybrid_bm25,
            rerank_enabled=primary_cfg.rerank_enabled,
            rerank_model=primary_cfg.rerank_model,
            query_strategy=primary_cfg.query_strategy,
        )
        return [
            RetrievedChunkItem(
                parent_id=c.parent_id,
                kb_id=c.kb_id,
                doc_id=c.doc_id,
                file_name=c.file_name,
                section_path=c.section_path,
                content=c.content,
                score=c.score,
            )
            for c in chunks
        ]
