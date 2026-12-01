from __future__ import annotations

import asyncio
from pathlib import Path
import shutil
from uuid import UUID, uuid4

from fastapi import UploadFile
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.config import settings
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.llm import model_registry
from app.infra.milvus import get_embedding_store
from app.rag.embedding_index import EMBEDDING_INDEX_MODEL, indexed_embedding_model
from app.rag import (
    DocumentParseError,
    HybridParentRetriever,
    validate_upload_supported,
)

from app.rag.parse_checkpoint import ParseCheckpoint

from .exceptions import KnowledgeBaseNotFoundError, KnowledgeDocumentNotFoundError
from .models import KnowledgeBase, KnowledgeDocument
from .notifications import notify_ingestion_change
from .repository import KnowledgeRepository
from .schemas import (
    CreateKnowledgeBaseRequest,
    DeleteDocumentRequest,
    DeleteKnowledgeBaseRequest,
    KnowledgeBaseItem,
    KnowledgeDocumentItem,
    KnowledgeRetrievalConfig,
    RetrievedChunkItem,
    RetrievePreviewRequest,
    RetryDocumentRequest,
    ToggleDocumentRequest,
    UpdateKnowledgeConfigRequest,
)

logger = get_logger(__name__)


class KnowledgeService:
    """知识库应用服务：协调元数据、文件存储、父子分块入库与混合检索"""

    def __init__(self, session: AsyncSession) -> None:
        self.repo = KnowledgeRepository(session)
        self.retriever = HybridParentRetriever()

    @staticmethod
    def _default_config() -> dict:
        embedding_model = model_registry.resolve_role("embedding")
        config = KnowledgeRetrievalConfig(
            embedding_model=embedding_model,
            rerank_model=model_registry.resolve_role("rerank"),
        ).model_dump()
        return {**config, EMBEDDING_INDEX_MODEL: embedding_model}

    @staticmethod
    def _to_doc_item(doc: KnowledgeDocument) -> KnowledgeDocumentItem:
        return KnowledgeDocumentItem(
            doc_id=doc.id,
            name=doc.file_name,
            size_bytes=doc.size_bytes,
            file_type=doc.file_type,
            parent_chunks=doc.parent_chunks,
            child_chunks=doc.child_chunks,
            enabled=doc.enabled,
            status=doc.status,  # type: ignore[arg-type]
            error_message=doc.error_message,
            ingest_stage=doc.ingest_stage,
            uploaded_at=doc.created_at,
        )

    @classmethod
    def _to_kb_item(cls, kb: KnowledgeBase, docs: list[KnowledgeDocument]) -> KnowledgeBaseItem:
        return KnowledgeBaseItem(
            kb_id=kb.id,
            name=kb.name,
            description=kb.description,
            updated_at=kb.updated_at,
            config=KnowledgeRetrievalConfig.model_validate({
                **kb.config, "embedding_model": indexed_embedding_model(kb.config),
            }),
            documents=[cls._to_doc_item(d) for d in docs],
        )

    async def list_knowledge_bases(self, user_id: int) -> list[KnowledgeBaseItem]:
        """获取当前用户的全部知识库及其下属文档列表"""
        kbs = await self.repo.list_kbs_by_user(user_id)
        docs = await self.repo.list_docs_by_user(user_id)

        docs_by_kb: dict[UUID, list[KnowledgeDocument]] = {}
        for doc in docs:
            docs_by_kb.setdefault(doc.kb_id, []).append(doc)

        items = [self._to_kb_item(kb, docs_by_kb.get(kb.id, [])) for kb in kbs]
        paths = {doc.id: Path(doc.storage_path) for doc in docs if doc.status != "ready"}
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
        kb = await self.repo.create_kb(
            user_id=user_id,
            name=request.name.strip(),
            description=request.description.strip(),
            config=self._default_config(),
        )
        logger.info("创建知识库", user_id=user_id, kb_id=str(kb.id), name=kb.name)
        return self._to_kb_item(kb, [])

    async def update_config(
        self,
        user_id: int,
        request: UpdateKnowledgeConfigRequest,
    ) -> KnowledgeBaseItem:
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        embedding_model = request.config.embedding_model
        if embedding_model != indexed_embedding_model(kb.config):
            if embedding_model not in model_registry.list_embeddings():
                raise ApplicationError(
                    f"向量模型 {embedding_model!r} 未加载或不可用", code="INVALID_ROLE_MODEL", status_code=422,
                )
            if await self.repo.list_docs_by_kb(kb.id):
                raise ConflictError(
                    "已有文档的知识库更换向量模型需要重建索引", code="EMBEDDING_INDEX_CONFLICT",
                )
        if (
            request.config.rerank_enabled
            and request.config.rerank_model not in model_registry.list_rerankers()
        ):
            raise ApplicationError(
                f"精排模型 '{request.config.rerank_model}' 未加载或不可用",
                code="RERANK_MODEL_NOT_FOUND",
                status_code=422,
            )
        updated = await self.repo.update_kb_config(
            kb, {**request.config.model_dump(), EMBEDDING_INDEX_MODEL: embedding_model},
        )
        docs = await self.repo.list_docs_by_kb(updated.id)
        logger.info("更新知识库检索配置", user_id=user_id, kb_id=str(updated.id))
        return self._to_kb_item(updated, docs)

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
        model_name = indexed_embedding_model(kb.config)
        await self.repo.delete_kb(kb)
        try:
            store = await get_embedding_store(model_name)
            await store.delete_by_expr(f'kb_id == "{kb_id}"')
        except Exception:  # noqa: BLE001
            logger.warning("清理已删知识库的 Milvus 向量失败", user_id=user_id, kb_id=str(kb_id), exc_info=True)

        kb_dir = settings.rag.storage_path / str(user_id) / str(kb_id)
        if kb_dir.exists():
            await asyncio.to_thread(shutil.rmtree, kb_dir, ignore_errors=True)

        logger.info("删除知识库完成", user_id=user_id, kb_id=str(kb_id))
        return OkResponse()

    async def upload_document(
        self,
        user_id: int,
        kb_id: UUID,
        upload_file: UploadFile,
    ) -> KnowledgeDocumentItem:
        """持久化原始文件和分块配置，并提交到后台队列。"""
        kb = await self.repo.get_owned_kb(user_id, kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        safe_name = Path(upload_file.filename or "untitled.txt").name
        file_type = validate_upload_supported(safe_name)
        model_name = indexed_embedding_model(kb.config)
        config = KnowledgeRetrievalConfig.model_validate({**kb.config, "embedding_model": model_name})

        doc_id = uuid4()
        dest_dir = settings.rag.storage_path / str(user_id) / str(kb_id)
        dest_path = dest_dir / f"{doc_id}{Path(safe_name).suffix.lower()}"

        max_bytes = settings.rag.max_upload_size_bytes

        def save_original() -> int:
            dest_dir.mkdir(parents=True, exist_ok=True)
            written = 0
            with dest_path.open("xb") as output:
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

        try:
            await upload_file.seek(0)
            size_bytes = await asyncio.to_thread(save_original)
            if not size_bytes:
                raise DocumentParseError("上传文件为空")
            doc = await self.repo.create_document(
                KnowledgeDocument(
                    id=doc_id,
                    kb_id=kb_id,
                    user_id=user_id,
                    file_name=safe_name,
                    file_type=file_type,
                    size_bytes=size_bytes,
                    storage_path=str(dest_path),
                    enabled=True,
                    status="processing",
                    ingest_config={**config.model_dump(), EMBEDDING_INDEX_MODEL: model_name},
                    ingest_stage="queued",
                )
            )
        except Exception:
            dest_path.unlink(missing_ok=True)
            raise

        return self._to_doc_item(doc)

    async def retry_document(self, user_id: int, request: RetryDocumentRequest) -> KnowledgeDocumentItem:
        doc = await self.repo.get_owned_doc(user_id, request.doc_id)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        kb = await self.repo.get_owned_kb(user_id, doc.kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()
        doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()
        if doc.status != "failed":
            raise ConflictError("只有入库失败的文档可以重试", code="DOCUMENT_NOT_FAILED")
        if not Path(doc.storage_path).is_file():
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING")
        validate_upload_supported(doc.file_name)
        if doc.ingest_config is None:
            doc.ingest_config = KnowledgeRetrievalConfig.model_validate(kb.config).model_dump()
        doc.status = "processing"
        doc.ingest_stage = "queued"
        doc.error_message = None
        await notify_ingestion_change(self.repo.session, user_id)
        await self.repo.session.commit()
        return self._to_doc_item(doc)

    async def toggle_document(
        self,
        user_id: int,
        request: ToggleDocumentRequest,
    ) -> KnowledgeDocumentItem:
        doc = await self.repo.get_owned_doc(user_id, request.doc_id)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()

        updated = await self.repo.set_document_enabled(doc, request.enabled)
        logger.info(
            "切换文档启用状态",
            user_id=user_id,
            doc_id=str(updated.id),
            enabled=updated.enabled,
        )
        return self._to_doc_item(updated)

    async def delete_document(
        self,
        user_id: int,
        request: DeleteDocumentRequest,
    ) -> OkResponse:
        doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)
        if doc is None:
            raise KnowledgeDocumentNotFoundError()

        if doc.status == "processing":
            raise ConflictError("文档仍在等待或执行入库", code="DOCUMENT_INGESTION_ACTIVE")
        doc_id = doc.id
        storage_file = Path(doc.storage_path)
        ingest_config = doc.ingest_config or {}
        await self.repo.delete_document(doc)
        try:
            store = await get_embedding_store(indexed_embedding_model(ingest_config))
            await store.delete_by_expr(f'doc_id == "{doc_id}"')
        except Exception:  # noqa: BLE001
            logger.warning("清理已删文档的 Milvus 向量失败", user_id=user_id, doc_id=str(doc_id), exc_info=True)
        await asyncio.to_thread(storage_file.unlink, missing_ok=True)
        await asyncio.to_thread(shutil.rmtree, ParseCheckpoint(storage_file).path, ignore_errors=True)

        logger.info("删除知识库文档完成", user_id=user_id, doc_id=str(doc_id))
        return OkResponse()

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
        primary_cfg = KnowledgeRetrievalConfig.model_validate(primary.config)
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
