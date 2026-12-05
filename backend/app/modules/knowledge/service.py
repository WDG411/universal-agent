# 协调知识库权限、文件系统、队列与检索。上传、建议和提交拥有独立的时序及错误处理。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio  # 使用 Python 异步任务与事件循环。
from pathlib import Path  # 以结构化路径访问本地存储。
import shutil  # 引入 shutil，供下文使用。
from uuid import UUID, uuid4  # 使用贯穿 API、数据库和检查点的标准标识类型，并生成独立的随机标识。

from fastapi import UploadFile  # 引入 UploadFile，供下文使用。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.common.schemas import OkResponse  # 引入 OkResponse，供下文使用。
from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import ApplicationError, ConflictError  # 引入供本文件共用的 ApplicationError、ConflictError。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.modules.models.credentials import decrypt_key, encrypt_key
from app.modules.models.service import get_user_catalog  # 引入 model_registry，供下文使用。
from app.infra.llm import ModelNotFoundError
from app.infra.milvus import collection_name_for_model, delete_vectors_for_collection, get_embedding_store  # 引入 get_embedding_store，供下文使用。
# 引入供本文件共用的 ChunkingConfig、ChunkingRecommendation、recommend_chunking。
from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkingRecommendation, recommend_chunking
from .ingestion.parsers import validate_upload_supported  # 引入 validate_upload_supported，供下文使用。
from .retrieval.retriever import HybridParentRetriever  # 创建支持多路召回与重排的父块检索器。

from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint  # 引入 ParseCheckpoint，供下文使用。

# 引入供本文件共用的 DocumentParseError、KnowledgeBaseNotFoundError、KnowledgeDocumentNotFound…。
from .exceptions import DocumentParseError, KnowledgeBaseNotFoundError, KnowledgeDocumentNotFoundError
from .models import IngestionJob, KnowledgeBase, KnowledgeDocument  # 引入供本文件共用的 IngestionJob、KnowledgeBase、KnowledgeDocument。
from .repository import KnowledgeRepository  # 引入 KnowledgeRepository，供下文使用。
from .schemas import (  # 从 .schemas 引入下面这组依赖。
    CreateKnowledgeBaseRequest,  # 补全当前多行表达式的组成项。
    DeleteDocumentRequest,  # 补全当前多行表达式的组成项。
    DeleteKnowledgeBaseRequest,  # 补全当前多行表达式的组成项。
    IngestDocumentRequest,  # 补全当前多行表达式的组成项。
    KnowledgeBaseItem,  # 补全当前多行表达式的组成项。
    KnowledgeDocumentItem,
    KnowledgeSettingsResponse,  # 补全当前多行表达式的组成项。
    KnowledgeRetrievalConfig,  # 补全当前多行表达式的组成项。
    RecommendChunkingRequest,  # 补全当前多行表达式的组成项。
    RetrievedChunkItem,  # 补全当前多行表达式的组成项。
    RetrievePreviewRequest,  # 补全当前多行表达式的组成项。
    RetryDocumentRequest,  # 补全当前多行表达式的组成项。
    ToggleDocumentRequest,  # 补全当前多行表达式的组成项。
    UpdateKnowledgeBaseRequest,
    UpdateKnowledgeConfigRequest,
    UpdateKnowledgeSettingsRequest,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


class KnowledgeService:  # 定义 KnowledgeService 的数据结构与行为。
    """知识库应用服务：协调元数据、文件存储、父子分块入库与混合检索"""

    def __init__(self, session: AsyncSession, retriever: HybridParentRetriever | None = None) -> None:  # 初始化实例持有的依赖与内部状态。
        self.repo = KnowledgeRepository(session)  # 创建 KnowledgeRepository 实例，结果存入self.repo。
        self.retriever = retriever if retriever is not None else HybridParentRetriever()  # 按当前条件为self.retriever选择对应值。

    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _kb_config(kb: KnowledgeBase) -> KnowledgeRetrievalConfig:  # 声明 _kb_config 入口，具体输入和返回值由签名约束。
        # 运行时重组公共 API 配置。数据库把向量模型作为外键单独保存。
        return KnowledgeRetrievalConfig.model_validate({**kb.config, "embedding_model": kb.embedding_model})  # 返回校验并构造数据模型。

    # 构造前端文档视图，内部路径和完整入库快照由服务端保存。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _to_doc_item(doc: KnowledgeDocument, job: IngestionJob | None = None) -> KnowledgeDocumentItem:  # 声明 _to_doc_item 入口，具体输入和返回值由签名约束。
        # 尚未确认入库的上传没有任务，API 对应字段为空。
        stage = job.status if job is not None else None  # 按当前条件为stage选择对应值。
        return KnowledgeDocumentItem(  # 返回创建 KnowledgeDocumentItem 实例。
            doc_id=doc.id,  # 提供文档 ID。
            name=doc.file_name,  # 为调用传入 name。
            size_bytes=doc.size_bytes,  # 为调用传入 size_bytes。
            file_type=doc.file_type,  # 为调用传入 file_type。
            parent_chunks=doc.parent_chunks,  # 提供父块列表或数量。
            child_chunks=doc.child_chunks,  # 提供子块列表或数量。
            enabled=doc.enabled,  # 提供是否启用。
            status=doc.status,  # type: ignore[arg-type]
            error_message=job.error_message if job is not None else None,  # 为调用传入 error_message。
            ingest_stage=stage if stage in ("queued", "parsing", "indexing") else None,  # 为调用传入 ingest_stage。
            uploaded_at=doc.created_at,  # 为调用传入 uploaded_at。
        )  # 结束 KnowledgeDocumentItem 的参数列表。

    # 返回知识库配置及文档汇总，向量字段以实际索引绑定为准。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def _to_kb_item(  # 声明 _to_kb_item 入口，具体输入和返回值由签名约束。
        cls, kb: KnowledgeBase, docs: list[tuple[KnowledgeDocument, IngestionJob | None]],  # 接收参数 cls，类型由签名约束。
    ) -> KnowledgeBaseItem:  # 使用KnowledgeBaseItem作为当前表达式的输入。
        return KnowledgeBaseItem(  # 返回创建 KnowledgeBaseItem 实例。
            kb_id=kb.id,  # 提供知识库 ID。
            name=kb.name,  # 为调用传入 name。
            description=kb.description,  # 提供可读约束说明。
            updated_at=kb.updated_at,  # 为调用传入 updated_at。
            config=cls._kb_config(kb),  # 提供执行配置。
            documents=[cls._to_doc_item(doc, job) for doc, job in docs],  # 为调用传入 documents。
        )  # 结束 KnowledgeBaseItem 的参数列表。

    # 批量读取用户的库与文件，再用检查点补全进行中的 PDF 页数进度。
    async def list_knowledge_bases(self, user_id: int) -> list[KnowledgeBaseItem]:  # 批量读取用户的库与文件，再用检查点补全进行中的 PDF 页数进度。
        """获取当前用户的全部知识库及其下属文档列表"""
        kbs = await self.repo.list_kbs_by_user(user_id)  # 等待list_kbs_by_user 的结果，结果存入kbs。
        # 用同一查询读取文档和最新执行尝试，避免把一次重试的状态和旧错误拼在一起。
        docs = await self.repo.list_documents_with_jobs(user_id)  # 等待list_documents_with_jobs 的结果，结果存入docs。

        # 先按库分组再生成 DTO，前端得到知识库与对应文件列表。
        docs_by_kb: dict[UUID, list[tuple[KnowledgeDocument, IngestionJob | None]]] = {}  # 设置docs_by_kb并声明其类型。
        for doc, job in docs:  # 逐项处理docs中的 有序元组。
            docs_by_kb.setdefault(doc.kb_id, []).append((doc, job))  # 把当前项追加到末尾。

        items = [self._to_kb_item(kb, docs_by_kb.get(kb.id, [])) for kb in kbs]  # 设置items。
        paths = {doc.id: Path(doc.storage_path) for doc, _ in docs if doc.status in {"processing", "failed"}}  # 设置paths。
        progress = await asyncio.to_thread(  # 等待to_thread 的结果，结果存入progress。
            lambda: {doc_id: ParseCheckpoint(path).progress() for doc_id, path in paths.items()}  # 使用path作为当前表达式的输入。
        )  # 结束 asyncio.to_thread 的参数列表。
        for item in items:  # 逐项处理items中的 item。
            for doc in item.documents:  # 逐项处理item的 documents中的 doc。
                if doc.doc_id in progress:  # 仅当条件成立时执行：文档 ID属于progress。
                    doc.pages_done, doc.pages_total = progress[doc.doc_id]  # 设置(doc.pages_done, doc.pages_total)。
        return items  # 返回items。

    async def create_knowledge_base(  # 声明异步 create_knowledge_base 入口，具体输入和返回值由签名约束。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        request: CreateKnowledgeBaseRequest,  # 传入当前请求。
    ) -> KnowledgeBaseItem:  # 使用KnowledgeBaseItem作为当前表达式的输入。
        catalog = await get_user_catalog(user_id)
        embedding_model = catalog.list_roles().get("embedding")
        if embedding_model is None or embedding_model not in catalog.list_embeddings():
            raise ApplicationError("请先配置可用的默认向量模型", code="MODEL_ROLE_UNAVAILABLE", status_code=422)
        rerank_model = catalog.list_roles().get("rerank", "")
        defaults = KnowledgeRetrievalConfig(  # 创建 KnowledgeRetrievalConfig 实例，结果存入defaults。
            embedding_model=embedding_model,  # 提供索引向量模型。
            rerank_model=rerank_model,  # 提供重排模型。
            rerank_enabled=rerank_model in catalog.list_rerankers(),  # 为调用传入 rerank_enabled。
        )  # 结束 KnowledgeRetrievalConfig 的参数列表。
        kb = await self.repo.create_kb(  # 等待组装 kb，结果存入kb。
            user_id=user_id,  # 提供账户 ID。
            name=request.name.strip(),  # 为调用传入 name。
            description=request.description.strip(),  # 提供可读约束说明。
            config=defaults.model_dump(exclude={"embedding_model"}),  # 为调用传入 exclude。
            embedding_model=defaults.embedding_model,  # 提供索引向量模型。
        )  # 结束 self.repo.create_kb 的参数列表。
        logger.info("创建知识库", user_id=user_id, kb_id=str(kb.id), name=kb.name)  # 记录关键运行进展。
        return self._to_kb_item(kb, [])  # 返回_to_kb_item 的结果。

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
        return self._to_kb_item(updated, docs)

    # 检验模型存在性和索引相容性。已有提交文档时更换嵌入模型需要单独重建。
    async def update_config(  # 检验模型存在性和索引相容性。已有提交文档时更换嵌入模型需要单独重建。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        request: UpdateKnowledgeConfigRequest,  # 传入当前请求。
    ) -> KnowledgeBaseItem:  # 使用KnowledgeBaseItem作为当前表达式的输入。
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)  # 等待读取 owned_kb，结果存入kb。
        if kb is None:  # 仅当条件成立时执行：kb指向空值。
            raise KnowledgeBaseNotFoundError()  # 抛出创建 KnowledgeBaseNotFoundError 实例，交由上层处理。

        catalog = await get_user_catalog(user_id)
        embedding_model = request.config.embedding_model  # 设置索引向量模型。
        if embedding_model != kb.embedding_model:  # 仅当条件成立时执行：索引向量模型不同于索引向量模型。
            if embedding_model not in catalog.list_embeddings():  # 仅当条件成立时执行：索引向量模型不在list_embeddings 的结果。
                raise ApplicationError(  # 抛出创建 ApplicationError 实例，交由上层处理。
                    f"向量模型 {embedding_model!r} 未加载或不可用", code="INVALID_ROLE_MODEL", status_code=422,  # 提供HTTP 状态码。
                )  # 结束 ApplicationError 的参数列表。
            if any(doc.status != "uploaded" for doc in await self.repo.list_docs_by_kb(kb.id)):  # 仅当条件成立时执行：any 的结果。
                raise ConflictError(  # 抛出创建 ConflictError 实例，交由上层处理。
                    "已有文档的知识库更换向量模型需要重建索引", code="EMBEDDING_INDEX_CONFLICT",  # 为调用传入 code。
                )  # 结束 ConflictError 的参数列表。
        if (  # 仅当条件成立时执行：执行配置的 rerank_enabled且重排模型不在list_rerankers 的结果。
            (request.config.rerank_enabled or request.config.rerank_model)
            and request.config.rerank_model not in catalog.list_rerankers()  # 本条件也必须满足才能进入该分支。
        ):  # 结束参数声明，进入函数体。
            raise ApplicationError(  # 抛出创建 ApplicationError 实例，交由上层处理。
                f"精排模型 '{request.config.rerank_model}' 未加载或不可用",  # 使用当前请求作为当前表达式的输入。
                code="RERANK_MODEL_NOT_FOUND",  # 为调用传入 code。
                status_code=422,  # 提供HTTP 状态码。
            )  # 结束 ApplicationError 的参数列表。
        updated = await self.repo.update_kb_config(  # 等待update_kb_config 的结果，结果存入updated。
            kb, request.config.model_dump(exclude={"embedding_model"}), embedding_model,  # 为调用传入 exclude。
        )  # 结束 self.repo.update_kb_config 的参数列表。
        docs = await self.repo.list_documents_with_jobs(user_id, updated.id)  # 等待list_documents_with_jobs 的结果，结果存入docs。
        logger.info("更新知识库检索配置", user_id=user_id, kb_id=str(updated.id))  # 记录关键运行进展。
        return self._to_kb_item(updated, docs)  # 返回_to_kb_item 的结果。

    # 防止删除队列仍在处理的库，顺序管理业务数据、向量和文件清理。
    @staticmethod
    async def _delete_vectors_before_pg(
        user_id: int,
        model_name: str,
        expr: str,
        *,
        resource: str,
        resource_id: str,
        generations: list[tuple[str, UUID]] | None = None,
    ) -> None:
        """在删除 PostgreSQL 业务记录前清理新旧全部索引代际的 Milvus 向量；任一代失败即中止以支持重试。"""
        collections: list[str] = []
        seen: set[str] = set()
        for gen_model, catalog_id in generations or []:
            col = collection_name_for_model(gen_model, str(catalog_id))
            if col not in seen:
                seen.add(col)
                collections.append(col)

        fallback_store = None
        try:
            catalog = await get_user_catalog(user_id)
            current_col = collection_name_for_model(model_name, catalog.embedding_index_key(model_name))
            if current_col not in seen:
                seen.add(current_col)
                if not collections:
                    fallback_store = await get_embedding_store(model_name, catalog=catalog)
                else:
                    collections.append(current_col)
        except ModelNotFoundError:
            if not collections:
                logger.warning(
                    "删除资源时关联向量模型已不可用且无历史代际记录，跳过 Milvus 清理",
                    user_id=user_id, resource=resource, resource_id=resource_id, model=model_name,
                )
                return

        try:
            if fallback_store is not None:
                await fallback_store.delete_by_expr(expr)
            for collection_name in collections:
                await delete_vectors_for_collection(collection_name, expr)
        except Exception as exc:  # noqa: BLE001
            logger.error(
                "清理 Milvus 向量失败，中止删除以防残留幽灵向量",
                user_id=user_id, resource=resource, resource_id=resource_id, collections=collections, exc_info=True,
            )
            raise ApplicationError(
                f"向量库暂不可用，未能清理{resource}索引，请稍后重试",
                status_code=503,
                code="VECTOR_STORE_UNAVAILABLE",
            ) from exc

    async def delete_knowledge_base(  # 防止删除队列仍在处理的库，顺序管理业务数据、向量和文件清理。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        request: DeleteKnowledgeBaseRequest,  # 传入当前请求。
    ) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
        kb = await self.repo.get_owned_kb(user_id, request.kb_id, lock=True)  # 等待读取 owned_kb，结果存入kb。
        if kb is None:  # 仅当条件成立时执行：kb指向空值。
            raise KnowledgeBaseNotFoundError()  # 抛出创建 KnowledgeBaseNotFoundError 实例，交由上层处理。
        docs = await self.repo.list_docs_by_kb(kb.id)  # 等待list_docs_by_kb 的结果，结果存入docs。
        if any(doc.status == "processing" for doc in docs):  # 仅当条件成立时执行：any 的结果。
            raise ConflictError("知识库仍有待入库的文档", code="DOCUMENT_INGESTION_ACTIVE")  # 抛出创建 ConflictError 实例，交由上层处理。

        kb_id = kb.id  # 设置知识库 ID。
        model_name = kb.embedding_model  # 设置模型名称。
        generations = await self.repo.list_vector_generations_for_kb(kb_id)
        if generations or any(doc.status == "ready" for doc in docs):
            await self._delete_vectors_before_pg(
                user_id,
                model_name,
                f'kb_id == "{kb_id}"',
                resource="知识库",
                resource_id=str(kb_id),
                generations=generations,
            )
        await self.repo.delete_kb(kb)  # 向量清理确认后再删除业务记录，避免残留幽灵向量。

        kb_dir = settings.rag.storage_path / str(user_id) / str(kb_id)  # 设置kb_dir。
        if kb_dir.exists():  # 仅当条件成立时执行：exists 的结果。
            await asyncio.to_thread(shutil.rmtree, kb_dir, ignore_errors=True)  # 等待to_thread 的结果完成。

        logger.info("删除知识库完成", user_id=user_id, kb_id=str(kb_id))  # 记录关键运行进展。
        return OkResponse()  # 返回创建 OkResponse 实例。

    # 流式写入原文件，并创建 uploaded 记录。文件相对路径由服务端控制。
    async def upload_document(  # 流式写入原文件，并创建 uploaded 记录。文件相对路径由服务端控制。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        kb_id: UUID,  # 传入知识库 ID。
        upload_file: UploadFile,  # 接收参数 upload_file，类型由签名约束。
    ) -> KnowledgeDocumentItem:  # 使用KnowledgeDocumentItem作为当前表达式的输入。
        """保存待确认的原始文件。"""
        kb = await self.repo.get_owned_kb(user_id, kb_id, lock=True)  # 等待读取 owned_kb，结果存入kb。
        if kb is None:  # 仅当条件成立时执行：kb指向空值。
            raise KnowledgeBaseNotFoundError()  # 抛出创建 KnowledgeBaseNotFoundError 实例，交由上层处理。

        safe_name = Path(upload_file.filename or "untitled.txt").name  # 设置safe_name。
        file_type = validate_upload_supported(safe_name, require_parser=False)  # validate_upload_supported 的结果，结果存入file_type。

        doc_id = uuid4()  # 生成独立的随机标识，结果存入文档 ID。
        dest_dir = settings.rag.storage_path / str(user_id) / str(kb_id)  # 设置dest_dir。
        dest_path = dest_dir / f"{doc_id}{Path(safe_name).suffix.lower()}"  # 设置dest_path。

        max_bytes = settings.rag.max_upload_size_bytes  # 设置max_bytes。

        # 分段写入并逐段检查最大体积，便于清理异常中止留下的半成品。
        def save_original() -> int:  # 分段写入并逐段检查最大体积，便于清理异常中止留下的半成品。
            dest_dir.mkdir(parents=True, exist_ok=True)  # 确保所需目录存在。
            written = 0  # 设置written。
            with dest_path.open("xb") as output:  # 在受控上下文中open 的结果，退出时自动清理。
                while chunk := upload_file.file.read(1024 * 1024):  # 继续迭代，直到条件变化：取得read 的结果并暂存。
                    written += len(chunk)  # 在原值基础上更新written。
                    if written > max_bytes:  # 仅当条件成立时执行：written大于max_bytes。
                        limit_mb = max(1, max_bytes // (1024 * 1024))  # max 的结果，结果存入limit_mb。
                        raise ApplicationError(  # 抛出创建 ApplicationError 实例，交由上层处理。
                            f"上传文件超过体积限制（最大 {limit_mb} MB）",  # 提供当前调用所需的文本或标识。
                            code="FILE_TOO_LARGE",  # 为调用传入 code。
                            status_code=413,  # 提供HTTP 状态码。
                        )  # 结束 ApplicationError 的参数列表。
                    output.write(chunk)  # 调用 write 处理当前值。
                return written  # 返回written。

        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            await upload_file.seek(0)  # 等待seek 的结果完成。
            size_bytes = await asyncio.to_thread(save_original)  # 等待to_thread 的结果，结果存入size_bytes。
            if not size_bytes:  # 仅当条件成立时执行：未满足size_bytes。
                raise DocumentParseError("上传文件为空")  # 抛出创建 DocumentParseError 实例，交由上层处理。
            doc = await self.repo.create_document(  # 等待组装 document，结果存入doc。
                KnowledgeDocument(  # 使用KnowledgeDocument作为当前表达式的输入。
                    id=doc_id,  # 为调用传入 id。
                    kb_id=kb_id,  # 提供知识库 ID。
                    user_id=user_id,  # 提供账户 ID。
                    file_name=safe_name,  # 提供用户原始文件名。
                    file_type=file_type,  # 为调用传入 file_type。
                    size_bytes=size_bytes,  # 为调用传入 size_bytes。
                    storage_path=str(dest_path),  # 提供存储路径。
                    enabled=True,  # 提供是否启用。
                    status="uploaded",  # 提供当前状态。
                )  # 结束 KnowledgeDocument 的参数列表。
            )  # 结束 self.repo.create_document 的参数列表。
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            dest_path.unlink(missing_ok=True)  # 删除指定文件。
            raise  # 保留原异常与调用栈继续向外传播。

        return self._to_doc_item(doc)  # 返回_to_doc_item 的结果。

    # 校验文档当前在待入库状态，在慢速模型调用之前释放只读事务。
    async def recommend_document_chunking(  # 校验文档当前在待入库状态，在慢速模型调用之前释放只读事务。
        self, user_id: int, request: RecommendChunkingRequest,  # 传入当前实例。
    ) -> ChunkingRecommendation:  # 使用ChunkingRecommendation作为当前表达式的输入。
        doc = await self.repo.get_owned_doc(user_id, request.doc_id)  # 等待读取 owned_doc，结果存入doc。
        if doc is None:  # 仅当条件成立时执行：doc指向空值。
            raise KnowledgeDocumentNotFoundError()  # 抛出创建 KnowledgeDocumentNotFoundError 实例，交由上层处理。
        if doc.status != "uploaded":  # 仅当条件成立时执行：当前状态不同于「uploaded」。
            raise ConflictError("请为待入库的文档生成建议", code="DOCUMENT_NOT_UPLOADED")  # 抛出创建 ConflictError 实例，交由上层处理。
        kb = await self.repo.get_owned_kb(user_id, doc.kb_id)  # 等待读取 owned_kb，结果存入kb。
        if kb is None:  # 仅当条件成立时执行：kb指向空值。
            raise KnowledgeBaseNotFoundError()  # 抛出创建 KnowledgeBaseNotFoundError 实例，交由上层处理。

        source = Path(doc.storage_path)  # 创建 Path 实例，结果存入source。
        file_type, size_bytes = doc.file_type, doc.size_bytes  # 设置(file_type, size_bytes)。
        defaults = self._kb_config(kb).chunking()  # chunking 的结果，结果存入defaults。
        # 在外部模型调用前结束只读事务。
        await self.repo.session.rollback()  # 等待回滚当前事务完成。
        if not await asyncio.to_thread(source.is_file):  # 仅当条件成立时执行：未满足等待to_thread 的结果。
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING")  # 抛出创建 ConflictError 实例，交由上层处理。
        await get_user_catalog(user_id)
        return await recommend_chunking(source, user_id=user_id, file_type=file_type, size_bytes=size_bytes, defaults=defaults)  # 返回等待recommend_chunking 的结果。

    # 统一按知识库后文档的顺序锁定，串行化确认和重试对配置与状态的修改。
    async def _lock_document_for_queue(self, user_id: int, doc_id: UUID) -> tuple[KnowledgeBase, KnowledgeDocument]:
        doc = await self.repo.get_owned_doc(user_id, doc_id)  # 等待读取 owned_doc，结果存入doc。
        if doc is None:  # 仅当条件成立时执行：doc指向空值。
            raise KnowledgeDocumentNotFoundError()  # 抛出创建 KnowledgeDocumentNotFoundError 实例，交由上层处理。
        kb = await self.repo.get_owned_kb(user_id, doc.kb_id, lock=True)  # 等待读取 owned_kb，结果存入kb。
        if kb is None:  # 仅当条件成立时执行：kb指向空值。
            raise KnowledgeBaseNotFoundError()  # 抛出创建 KnowledgeBaseNotFoundError 实例，交由上层处理。
        doc = await self.repo.get_owned_doc(user_id, doc_id, lock=True)  # 等待读取 owned_doc，结果存入doc。
        if doc is None:  # 仅当条件成立时执行：doc指向空值。
            raise KnowledgeDocumentNotFoundError()  # 抛出创建 KnowledgeDocumentNotFoundError 实例，交由上层处理。
        return kb, doc  # 返回有序元组。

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

    # 入队前确认原文件和必要的解析配置仍可用。
    async def _validate_ingestion_source(self, user_id: int, doc: KnowledgeDocument) -> None:
        if not await asyncio.to_thread(Path(doc.storage_path).is_file):
            raise ConflictError("原始文件已丢失，请重新上传", code="DOCUMENT_SOURCE_MISSING")
        token = await self.resolve_mineru_token(user_id)
        validate_upload_supported(doc.file_name, mineru_token=token)

    # 重复提交相同策略时复用已有结果，策略冲突时报告状态错误。
    async def ingest_document(self, user_id: int, request: IngestDocumentRequest) -> KnowledgeDocumentItem:  # 重复提交相同策略时复用已有结果，策略冲突时报告状态错误。
        kb, doc = await self._lock_document_for_queue(user_id, request.doc_id)  # 等待_lock_document_for_queue 的结果，结果存入(kb, doc)。
        if doc.status != "uploaded":  # 仅当条件成立时执行：当前状态不同于「uploaded」。
            job = await self.repo.latest_job(doc.id)  # 等待latest_job 的结果，结果存入job。
            if doc.status in {"processing", "ready"} and (  # 仅当条件成立时执行：当前状态属于去重集合且本次入库的分块策略指向空值或job不指向空值且校验并构造数据模型等于本次入库的分块策略。
                request.chunking is None or (  # 使用固定值明确本项参数。
                    job is not None and ChunkingConfig.model_validate(job.chunking) == request.chunking  # 使用job作为当前表达式的输入。
                )  # 结束参数声明，进入函数体。
            ):  # 结束参数声明，进入函数体。
                return self._to_doc_item(doc, job)  # 返回_to_doc_item 的结果。
            raise ConflictError("文档已提交入库，已确认的分块策略不能更改", code="DOCUMENT_NOT_UPLOADED")  # 抛出创建 ConflictError 实例，交由上层处理。

        await self._validate_ingestion_source(user_id, doc)  # 等待_validate_ingestion_source 的结果完成。
        chunking = request.chunking or self._kb_config(kb).chunking()  # 设置本次入库的分块策略。
        job = await self.repo.queue_document(doc, chunking.model_dump(), kb.embedding_model)  # 等待queue_document 的结果，结果存入job。
        return self._to_doc_item(doc, job)  # 返回_to_doc_item 的结果。

    # 失败后保留原入库参数和已经成功的解析批次。
    async def retry_document(self, user_id: int, request: RetryDocumentRequest) -> KnowledgeDocumentItem:  # 失败后保留原入库参数和已经成功的解析批次。
        _, doc = await self._lock_document_for_queue(user_id, request.doc_id)  # 等待_lock_document_for_queue 的结果，结果存入(_, doc)。
        if doc.status != "failed":  # 仅当条件成立时执行：当前状态不同于「failed」。
            raise ConflictError("只有入库失败的文档可以重试", code="DOCUMENT_NOT_FAILED")  # 抛出创建 ConflictError 实例，交由上层处理。
        # 失败后新增尝试之前读取上一条的已确认参数，保持重试语义。
        previous = await self.repo.latest_job(doc.id)  # 等待latest_job 的结果，结果存入previous。
        if previous is None:  # 仅当条件成立时执行：previous指向空值。
            raise RuntimeError("失败的文档缺少入库任务记录")  # 抛出创建 RuntimeError 实例，交由上层处理。
        # 复用已完成的磁盘 OCR 批次，同时新任务拥有独立状态、错误与时间。
        if not previous.reuse_parent_chunks:  # 仅当条件成立时执行：未满足previous的 reuse_parent_chunks。
            await self._validate_ingestion_source(user_id, doc)  # 等待_validate_ingestion_source 的结果完成。
        job = await self.repo.queue_document(  # 等待queue_document 的结果，结果存入job。
            doc, previous.chunking, previous.embedding_model, reuse_parent_chunks=previous.reuse_parent_chunks,  # 为调用传入 reuse_parent_chunks。
        )  # 结束 self.repo.queue_document 的参数列表。
        return self._to_doc_item(doc, job)  # 返回_to_doc_item 的结果。

    # 通过数据库状态控制文档是否能被召回。
    async def toggle_document(  # 通过数据库状态控制文档是否能被召回。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        request: ToggleDocumentRequest,  # 传入当前请求。
    ) -> KnowledgeDocumentItem:  # 使用KnowledgeDocumentItem作为当前表达式的输入。
        doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)  # 等待读取 owned_doc，结果存入doc。
        if doc is None:  # 仅当条件成立时执行：doc指向空值。
            raise KnowledgeDocumentNotFoundError()  # 抛出创建 KnowledgeDocumentNotFoundError 实例，交由上层处理。

        job = await self.repo.latest_job(doc.id)  # 等待latest_job 的结果，结果存入job。
        updated = await self.repo.set_document_enabled(doc, request.enabled)  # 等待set_document_enabled 的结果，结果存入updated。
        logger.info(  # 记录关键运行进展。
            "切换文档启用状态",  # 提供当前调用所需的文本或标识。
            user_id=user_id,  # 提供账户 ID。
            doc_id=str(updated.id),  # 提供文档 ID。
            enabled=updated.enabled,  # 提供是否启用。
        )  # 结束参数声明，进入函数体。
        return self._to_doc_item(updated, job)  # 返回_to_doc_item 的结果。

    # 处理中的文档拒绝删除，纯上传未入队文件只清理原文件与相关记录。
    async def delete_document(  # 处理中的文档拒绝删除，纯上传未入队文件只清理原文件与相关记录。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        request: DeleteDocumentRequest,  # 传入当前请求。
    ) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
        doc = await self.repo.get_owned_doc(user_id, request.doc_id, lock=True)  # 等待读取 owned_doc，结果存入doc。
        if doc is None:  # 仅当条件成立时执行：doc指向空值。
            raise KnowledgeDocumentNotFoundError()  # 抛出创建 KnowledgeDocumentNotFoundError 实例，交由上层处理。

        if doc.status == "processing":  # 仅当条件成立时执行：当前状态等于「processing」。
            raise ConflictError("文档仍在等待或执行入库", code="DOCUMENT_INGESTION_ACTIVE")  # 抛出创建 ConflictError 实例，交由上层处理。
        doc_id = doc.id  # 设置文档 ID。
        storage_file = Path(doc.storage_path)  # 创建 Path 实例，结果存入storage_file。
        # 文件删除用最近一次任务的模型定位原向量集合。纯上传文档没有集合记录。
        job = await self.repo.latest_job(doc_id)
        generations = await self.repo.list_vector_generations_for_doc(doc_id)
        if job is not None or generations:
            await self._delete_vectors_before_pg(
                user_id,
                job.embedding_model if job is not None else generations[-1][0],
                f'doc_id == "{doc_id}"',
                resource="文档",
                resource_id=str(doc_id),
                generations=generations,
            )
        await self.repo.delete_document(doc)  # 向量清理确认后再删除文档与父块记录。
        await asyncio.to_thread(storage_file.unlink, missing_ok=True)  # 等待to_thread 的结果完成。
        await asyncio.to_thread(shutil.rmtree, ParseCheckpoint(storage_file).path, ignore_errors=True)  # 等待to_thread 的结果完成。

        logger.info("删除知识库文档完成", user_id=user_id, doc_id=str(doc_id))  # 记录关键运行进展。
        return OkResponse()  # 返回创建 OkResponse 实例。

    # 先校验全部目标知识库的归属，再用同一检索实现执行显式查询。
    async def retrieve_preview(  # 先校验全部目标知识库的归属，再用同一检索实现执行显式查询。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        request: RetrievePreviewRequest,  # 传入当前请求。
    ) -> list[RetrievedChunkItem]:  # 使用list作为当前表达式的输入。
        """校验知识库归属权后，使用与 Agent 一致的检索配置。"""
        unique_kb_ids = list(dict.fromkeys(request.kb_ids))  # 展开为列表，结果存入unique_kb_ids。
        owned_kbs = await self.repo.list_owned_kbs_by_ids(user_id, unique_kb_ids)  # 等待list_owned_kbs_by_ids 的结果，结果存入owned_kbs。
        # 显式召回必须校验所有指定库。如果有越权或缺失 ID，整次请求被拒绝。
        if len(owned_kbs) != len(unique_kb_ids):  # 仅当条件成立时执行：统计元素数量不同于统计元素数量。
            raise KnowledgeBaseNotFoundError()  # 抛出创建 KnowledgeBaseNotFoundError 实例，交由上层处理。

        primary = next(kb for kb in owned_kbs if kb.id == unique_kb_ids[0])  # 读取迭代器中的首个匹配值，结果存入primary。
        primary_cfg = self._kb_config(primary)  # _kb_config 的结果，结果存入primary_cfg。
        chunks = await self.retriever.retrieve(  # 等待retrieve 的结果，结果存入chunks。
            user_id=user_id,  # 提供账户 ID。
            query=request.query.strip(),  # 提供检索查询。
            kb_ids=unique_kb_ids,  # 提供知识库 ID 列表。
            top_k=request.top_k or primary_cfg.top_k,  # 提供最多返回的命中数。
            hybrid_bm25=primary_cfg.hybrid_bm25,  # 为调用传入 hybrid_bm25。
            rerank_enabled=primary_cfg.rerank_enabled,  # 为调用传入 rerank_enabled。
            rerank_model=primary_cfg.rerank_model,  # 提供重排模型。
            query_strategy=primary_cfg.query_strategy,  # 为调用传入 query_strategy。
        )  # 结束 self.retriever.retrieve 的参数列表。
        return [  # 返回逐项生成的列表。
            RetrievedChunkItem(  # 为返回值组装当前分项。
                parent_id=c.parent_id,  # 提供父块 ID。
                kb_id=c.kb_id,  # 提供知识库 ID。
                doc_id=c.doc_id,  # 提供文档 ID。
                file_name=c.file_name,  # 提供用户原始文件名。
                section_path=c.section_path,  # 提供章节层级。
                content=c.content,  # 提供正文内容。
                score=c.score,  # 提供相关性分数。
            )  # 结束 RetrievedChunkItem 的参数列表。
            for c in chunks  # 持续消费当前序列的元素。
        ]  # 结束参数声明，进入函数体。
