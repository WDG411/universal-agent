# 知识库 DTO 组装与多代际 Milvus 向量安全清理协作者（供知识库与文档子域服务共用）。

from __future__ import annotations

from uuid import UUID

from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.llm import ModelNotFoundError
from app.infra.milvus import collection_name_for_model, delete_vectors_for_collection, get_embedding_store
from app.modules.models.service import get_user_catalog

from .models import IngestionJob, KnowledgeBase, KnowledgeDocument
from .schemas import KnowledgeBaseItem, KnowledgeDocumentItem, KnowledgeRetrievalConfig

logger = get_logger(__name__)


def to_kb_config(kb: KnowledgeBase) -> KnowledgeRetrievalConfig:
    """运行时重组公共 API 配置，数据库把可选默认向量模型单独保存。"""
    return KnowledgeRetrievalConfig.model_validate({**kb.config, "embedding_model": kb.embedding_model or ""})


def to_doc_item(doc: KnowledgeDocument, job: IngestionJob | None = None) -> KnowledgeDocumentItem:
    """构造前端文档视图，透出该文档入库时实际使用的向量模型。"""
    stage = job.status if job is not None else None
    return KnowledgeDocumentItem(
        doc_id=doc.id,
        name=doc.file_name,
        size_bytes=doc.size_bytes,
        file_type=doc.file_type,
        parent_chunks=doc.parent_chunks,
        child_chunks=doc.child_chunks,
        enabled=doc.enabled,
        status=doc.status,  # type: ignore[arg-type]
        embedding_model=job.embedding_model if job is not None else None,
        error_message=job.error_message if job is not None else None,
        ingest_stage=stage if stage in ("queued", "parsing", "indexing") else None,
        uploaded_at=doc.created_at,
    )


def to_kb_item(
    kb: KnowledgeBase,
    docs: list[tuple[KnowledgeDocument, IngestionJob | None]],
) -> KnowledgeBaseItem:
    """返回知识库配置及文档汇总。"""
    return KnowledgeBaseItem(
        kb_id=kb.id,
        name=kb.name,
        description=kb.description,
        updated_at=kb.updated_at,
        config=to_kb_config(kb),
        documents=[to_doc_item(doc, job) for doc, job in docs],
    )


async def resolve_vector_collections(
    user_id: int,
    model_name: str,
    *,
    generations: list[tuple[str, UUID]] | None = None,
) -> list[str]:
    """解析资源涉及的全部新旧 Milvus 集合名（无副作用、不持数据库锁，供异步 Outbox 清理载荷使用）。"""
    collections: list[str] = []
    seen: set[str] = set()
    for gen_model, catalog_id in generations or []:
        col = collection_name_for_model(gen_model, str(catalog_id))
        if col not in seen:
            seen.add(col)
            collections.append(col)

    if model_name:
        try:
            catalog = await get_user_catalog(user_id)
            current_col = collection_name_for_model(model_name, catalog.embedding_index_key(model_name))
            if current_col not in seen:
                seen.add(current_col)
                collections.append(current_col)
        except ModelNotFoundError:
            pass

    return collections


async def delete_vectors_before_pg(
    user_id: int,
    model_name: str,
    expr: str,
    *,
    resource: str,
    resource_id: str,
    generations: list[tuple[str, UUID]] | None = None,
) -> None:
    """清理新旧全部索引代际的 Milvus 向量；任一代失败即中止以支持重试（调用方不得在 FOR UPDATE 锁内调用）。"""
    collections: list[str] = []
    seen: set[str] = set()
    for gen_model, catalog_id in generations or []:
        col = collection_name_for_model(gen_model, str(catalog_id))
        if col not in seen:
            seen.add(col)
            collections.append(col)

    fallback_store = None
    if model_name:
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

    if fallback_store is None and not collections:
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
