# 基础设施级 MQ 消费者处理器：资源异步清理（Milvus + MinIO）及统一消费者注册入口。
# 遵循单向分层架构：本模块位于 infra 层，禁止导入 app.modules.*，业务模块处理器通过回调注入。

from __future__ import annotations

from app.core.logging import get_logger
from app.infra.milvus import delete_vectors_for_collection
from app.infra.object_storage import get_object_storage

from .broker import EventBroker, EventHandler, EventMessage
from .consumer import IdempotentEventDispatcher
from .topology import QUEUE_CHAT_COMPLIANCE, QUEUE_KNOWLEDGE_INGEST, QUEUE_RESOURCE_CLEANUP

logger = get_logger(__name__)


async def handle_resource_cleanup(message: EventMessage) -> None:
    """幂等处理 resource.cleanup.requested 事件：异步清理 Milvus 向量集合与 MinIO 对象/前缀。"""
    payload = message.payload or {}
    collections: list[str] = []
    seen: set[str] = set()

    single_col = payload.get("milvus_collection")
    if isinstance(single_col, str) and single_col.strip():
        seen.add(single_col.strip())
        collections.append(single_col.strip())

    raw_cols = payload.get("milvus_collections")
    if isinstance(raw_cols, list):
        for item in raw_cols:
            if isinstance(item, str) and item.strip() and item.strip() not in seen:
                seen.add(item.strip())
                collections.append(item.strip())

    expr = payload.get("milvus_expr")
    if not isinstance(expr, str) or not expr.strip():
        kb_id = payload.get("kb_id")
        doc_ids = payload.get("doc_ids")
        if isinstance(kb_id, str) and kb_id.strip():
            expr = f'kb_id == "{kb_id.strip()}"'
        elif isinstance(doc_ids, list) and doc_ids:
            cleaned = [str(d).strip() for d in doc_ids if str(d).strip()]
            if len(cleaned) == 1:
                expr = f'doc_id == "{cleaned[0]}"'
            elif cleaned:
                joined = ", ".join(f'"{d}"' for d in cleaned)
                expr = f"doc_id in [{joined}]"
        else:
            expr = ""

    if collections and expr:
        for collection_name in collections:
            await delete_vectors_for_collection(collection_name, expr)

    store = get_object_storage()
    minio_uris = payload.get("minio_uris")
    if isinstance(minio_uris, list):
        for uri in minio_uris:
            if isinstance(uri, str) and uri.strip():
                await store.delete_object(uri.strip())

    minio_prefixes = payload.get("minio_prefixes")
    if isinstance(minio_prefixes, list):
        for prefix in minio_prefixes:
            if isinstance(prefix, str) and prefix.strip():
                await store.delete_prefix(prefix.strip())

    logger.info(
        "异步资源清理事件处理完成",
        event_key=message.event_key,
        collections=collections,
        minio_uri_count=len(minio_uris) if isinstance(minio_uris, list) else 0,
        minio_prefix_count=len(minio_prefixes) if isinstance(minio_prefixes, list) else 0,
    )


async def register_mq_consumers(
    broker: EventBroker,
    *,
    on_resource_cleanup: EventHandler = handle_resource_cleanup,
    on_knowledge_ingest: EventHandler | None = None,
    on_chat_compliance: EventHandler | None = None,
) -> None:
    """将全部核心业务队列以 IdempotentEventDispatcher 包装后注册到 EventBroker。"""
    await broker.consume(
        QUEUE_RESOURCE_CLEANUP,
        IdempotentEventDispatcher("resource_cleanup", on_resource_cleanup),
    )
    if on_knowledge_ingest is not None:
        await broker.consume(
            QUEUE_KNOWLEDGE_INGEST,
            IdempotentEventDispatcher("knowledge_ingest", on_knowledge_ingest),
        )
    if on_chat_compliance is not None:
        await broker.consume(
            QUEUE_CHAT_COMPLIANCE,
            IdempotentEventDispatcher("chat_compliance", on_chat_compliance),
        )
