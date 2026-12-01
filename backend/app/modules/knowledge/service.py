# 协调知识库权限、文件系统、队列与检索。上传、建议和提交拥有独立的时序及错误处理。

from __future__ import annotations

import asyncio
from pathlib import Path
import shutil
from typing import Any
from uuid import UUID, uuid4

from fastapi import UploadFile
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.config import settings
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.llm import model_registry
from app.infra.milvus import get_embedding_store
from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkingRecommendation, recommend_chunking
from app.modules.knowledge.index import EMBEDDING_INDEX_MODEL, indexed_embedding_model
from .ingestion.parsers import validate_upload_supported
from .retrieval.retriever import HybridParentRetriever

from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint

from .exceptions import DocumentParseError, KnowledgeBaseNotFoundError, KnowledgeDocumentNotFoundError
from .models import KnowledgeBase, KnowledgeDocument
from .repository import KnowledgeRepository
from .schemas import (
    CreateKnowledgeBaseRequest,
    DeleteDocumentRequest,
    DeleteKnowledgeBaseRequest,
    IngestDocumentRequest,
    KnowledgeBaseItem,
    KnowledgeDocumentItem,
    KnowledgeRetrievalConfig,
    RecommendChunkingRequest,
    RetrievedChunkItem,
    RetrievePreviewRequest,
    RetryDocumentRequest,
    ToggleDocumentRequest,
    UpdateKnowledgeConfigRequest,
)

logger = get_logger(__name__)


class KnowledgeService:
    """知识库应用服务：协调元数据、文件存储、父子分块入库与混合检索"""

    def __init__(self, session: AsyncSession, retriever: HybridParentRetriever | None = None) -> None:
        self.repo = KnowledgeRepository(session)
        self.retriever = retriever if retriever is not None else HybridParentRetriever()

    # 从模型注册表读取默认向量与排序模型，并保存真实索引绑定。
    @staticmethod
    def _default_config() -> dict:
        embedding_model = model_registry.resolve_role("embedding")
        config = KnowledgeRetrievalConfig(
            embedding_model=embedding_model,
            rerank_model=model_registry.resolve_role("rerank"),
        ).model_dump()
        return {**config, EMBEDDING_INDEX_MODEL: embedding_model}

    # 构造前端文档视图，内部路径和完整入库快照由服务端保存。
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

    # 返回知识库配置及文档汇总，向量字段以实际索引绑定为准。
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

    # 批量读取用户的库与文件，再用检查点补全进行中的 PDF 页数进度。
    async def list_knowledge_bases(self, user_id: int) -> list[KnowledgeBaseItem]:
        """获取当前用户的全部知识库及其下属文档列表"""
        kbs = await self.repo.list_kbs_by_user(user_id)
        docs = await self.repo.list_docs_by_user(user_id)

        docs_by_kb: dict[UUID, list[KnowledgeDocument]] = {}
        for doc in docs:
            docs_by_kb.setdefault(doc.kb_id, []).append(doc)

        items = [self._to_kb_item(kb, docs_by_kb.get(kb.id, [])) for kb in kbs]
        paths = {doc.id: Path(doc.storage_path) for doc in docs if doc.status in {"processing", "failed"}}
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

    # 检验模型存在性和索引相容性。已有提交文档时更换嵌入模型需要单独重建。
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
            if any(doc.status != "uploaded" for doc in await self.repo.list_docs_by_kb(kb.id)):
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

    # 防止删除队列仍在处理的库，顺序管理业务数据、向量和文件清理。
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

    # 流式写入原文件，并创建 uploaded 记录。文件相对路径由服务端控制。
    async def upload_document(
        self,
        user_id: int,
        kb_id: UUID,
        upload_file: UploadFile,
    ) -> KnowledgeDocumentItem:
        """保存待确认的原始文件。"""
        kb = await self.repo.get_owned_kb(user_id, kb_id, lock=True)
        if kb is None:
            raise KnowledgeBaseNotFoundError()

        safe_name = Path(upload_file.filename or "untitled.txt").name
        file_type = validate_upload_supported(safe_name, require_parser=False)

        doc_id = uuid4()
        dest_dir = settings.rag.storage_path / str(user_id) / str(kb_id)
        dest_path = dest_dir / f"{doc_id}{Path(safe_name).suffix.lower()}"

        max_bytes = settings.rag.max_upload_size_bytes

        # 分段写入并逐段检查最大体积，便于清理异常中止留下的半成品。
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
                    status="uploaded",
                )
            )
        except Exception:
            dest_path.unlink(missing_ok=True)
            raise

        return self._to_doc_item(doc)

    # 在确认时合并库默认值与本次覆盖，冻结给入库 Worker。
    @staticmethod
    def _ingest_config(kb: KnowledgeBase, chunking: ChunkingConfig | None = None) -> dict[str, Any]:
        model_name = indexed_embedding_model(kb.config)
        overrides = chunking.model_dump() if chunking else {}
        config = KnowledgeRetrievalConfig.model_validate({
            **kb.config, **overrides, "embedding_model": model_name,
        })
        return {**config.model_dump(), EMBEDDING_INDEX_MODEL: model_name}

    # 校验文档当前在待入库状态，在慢速模型调用之前释放只读事务。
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

        source = Path(doc.storage_path)
        file_type, size_bytes = doc.file_type, doc.size_bytes
        defaults = KnowledgeRetrievalConfig.model_validate(kb.config).chunking()
        # 在外部模型调用前结束只读事务。
        await self.repo.session.rollback()
        if not await asyncio.to_thread(source.is_file):
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING")
        return await recommend_chunking(source, file_type=file_type, size_bytes=size_bytes, defaults=defaults)

    # 统一按知识库后文档的顺序锁定，串行化确认和重试对配置与状态的修改。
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

    # 入队前确认原文件和必要的解析配置仍可用。
    @staticmethod
    async def _validate_ingestion_source(doc: KnowledgeDocument) -> None:
        if not await asyncio.to_thread(Path(doc.storage_path).is_file):
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING")
        validate_upload_supported(doc.file_name)

    # 重复提交相同策略时复用已有结果，策略冲突时报告状态错误。
    async def ingest_document(self, user_id: int, request: IngestDocumentRequest) -> KnowledgeDocumentItem:
        kb, doc = await self._lock_document_for_queue(user_id, request.doc_id)
        if doc.status != "uploaded":
            if doc.status in {"processing", "ready"} and (
                request.chunking is None or (
                    doc.ingest_config is not None
                    and KnowledgeRetrievalConfig.model_validate(doc.ingest_config).chunking() == request.chunking
                )
            ):
                return self._to_doc_item(doc)
            raise ConflictError("文档已提交入库，已确认的分块策略不能更改", code="DOCUMENT_NOT_UPLOADED")

        await self._validate_ingestion_source(doc)
        await self.repo.queue_document(doc, self._ingest_config(kb, request.chunking))
        return self._to_doc_item(doc)

    # 失败后保留原入库参数和已经成功的解析批次。
    async def retry_document(self, user_id: int, request: RetryDocumentRequest) -> KnowledgeDocumentItem:
        kb, doc = await self._lock_document_for_queue(user_id, request.doc_id)
        if doc.status != "failed":
            raise ConflictError("只有入库失败的文档可以重试", code="DOCUMENT_NOT_FAILED")
        await self._validate_ingestion_source(doc)
        await self.repo.queue_document(doc, doc.ingest_config or self._ingest_config(kb))
        return self._to_doc_item(doc)

    # 通过数据库状态控制文档是否能被召回。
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

    # 处理中的文档拒绝删除，纯上传未入队文件只清理原文件与相关记录。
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
        was_submitted = doc.status != "uploaded"
        await self.repo.delete_document(doc)
        if was_submitted:
            try:
                store = await get_embedding_store(indexed_embedding_model(ingest_config))
                await store.delete_by_expr(f'doc_id == "{doc_id}"')
            except Exception:  # noqa: BLE001
                logger.warning("清理已删文档的 Milvus 向量失败", user_id=user_id, doc_id=str(doc_id), exc_info=True)
        await asyncio.to_thread(storage_file.unlink, missing_ok=True)
        await asyncio.to_thread(shutil.rmtree, ParseCheckpoint(storage_file).path, ignore_errors=True)

        logger.info("删除知识库文档完成", user_id=user_id, doc_id=str(doc_id))
        return OkResponse()

    # 先校验全部目标知识库的归属，再用同一检索实现执行显式查询。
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
