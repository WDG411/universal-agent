# 基础设施级 MQ 消费者处理器：资源异步清理（Milvus + MinIO）及统一消费者注册入口。
# 遵循单向分层架构：本模块位于 infra 层，禁止导入 app.modules.*，业务模块处理器通过回调注入。

from __future__ import annotations

from typing import Any

from app.core.logging import get_logger
from app.infra.milvus import collection_name_for_model, delete_vectors_for_collection
from app.infra.object_storage import get_object_storage, is_minio_uri, parse_minio_uri

from .broker import EventBroker, EventHandler, EventMessage
from .consumer import IdempotentEventDispatcher
from .topology import QUEUE_CHAT_COMPLIANCE, QUEUE_KNOWLEDGE_INGEST, QUEUE_RESOURCE_CLEANUP

logger = get_logger(__name__)


def _quote_expr_values(values: list[str]) -> str:
    return ", ".join(f'"{val}"' for val in values)


def _format_vector_generation_clause(generations: list[int]) -> str:
    if len(generations) == 1:
        return f"vector_generation == {generations[0]}"
    joined = ", ".join(str(gen) for gen in generations)
    return f"vector_generation in [{joined}]"


def _build_base_filter_expr(payload: dict[str, Any], int_generations: list[int]) -> str:
    raw_expr = payload.get("milvus_expr")
    if isinstance(raw_expr, str) and raw_expr.strip():
        return raw_expr.strip()

    clauses: list[str] = []

    kb_id = payload.get("kb_id")
    kb_ids = payload.get("kb_ids")
    doc_id = payload.get("doc_id")
    doc_ids = payload.get("doc_ids")

    if isinstance(kb_id, str) and kb_id.strip():
        clauses.append(f'kb_id == "{kb_id.strip()}"')
    elif isinstance(kb_ids, list) and kb_ids:
        cleaned = [str(k).strip() for k in kb_ids if str(k).strip()]
        if len(cleaned) == 1:
            clauses.append(f'kb_id == "{cleaned[0]}"')
        elif cleaned:
            clauses.append(f"kb_id in [{_quote_expr_values(cleaned)}]")

    if isinstance(doc_id, str) and doc_id.strip():
        clauses.append(f'doc_id == "{doc_id.strip()}"')
    elif isinstance(doc_ids, list) and doc_ids:
        cleaned = [str(d).strip() for d in doc_ids if str(d).strip()]
        if len(cleaned) == 1:
            clauses.append(f'doc_id == "{cleaned[0]}"')
        elif cleaned:
            clauses.append(f"doc_id in [{_quote_expr_values(cleaned)}]")

    if int_generations:
        clauses.append(_format_vector_generation_clause(int_generations))

    return " and ".join(clauses)


def _build_target_expr(target: dict[str, Any]) -> str:
    raw_expr = target.get("milvus_expr") or target.get("expr")
    if isinstance(raw_expr, str) and raw_expr.strip():
        return raw_expr.strip()

    clauses: list[str] = []
    kb_id = target.get("kb_id")
    if isinstance(kb_id, str) and kb_id.strip():
        clauses.append(f'kb_id == "{kb_id.strip()}"')

    doc_id = target.get("doc_id")
    if isinstance(doc_id, str) and doc_id.strip():
        clauses.append(f'doc_id == "{doc_id.strip()}"')

    vec_gen = target.get("vector_generation")
    if vec_gen is not None and not isinstance(vec_gen, bool):
        if isinstance(vec_gen, int):
            clauses.append(f"vector_generation == {vec_gen}")
        elif isinstance(vec_gen, str) and vec_gen.strip():
            clauses.append(f'vector_generation == "{vec_gen.strip()}"')

    return " and ".join(clauses)


async def handle_resource_cleanup(message: EventMessage) -> None:
    """幂等处理 resource.cleanup.requested 事件：严格异步清理 Milvus 向量集合与 MinIO 对象/前缀。

    兼容统一契约：
    - `minio_uris: list[str]`
    - `minio_prefixes: list[str]`（支持纯前缀或 `minio://{bucket}/{prefix}`）
    - `milvus_collection` / `milvus_collections` / `milvus_expr`
    - `kb_id` / `kb_ids` / `doc_id` / `doc_ids`
    - `vector_generations`: `list[int]`（标量过滤）或 `list[list[str]]`（`[model_name, catalog_id]` 映射集合名）
    - `milvus_targets`: `list[dict]`（每项含 `kb_id` 与可选 `doc_id`、`vector_generation`、`collection`）
    """
    payload = message.payload or {}
    collections: list[str] = []
    seen_cols: set[str] = set()

    def _add_collection(name: str) -> None:
        cleaned = name.strip()
        if cleaned and cleaned not in seen_cols:
            seen_cols.add(cleaned)
            collections.append(cleaned)

    single_col = payload.get("milvus_collection")
    if isinstance(single_col, str):
        _add_collection(single_col)

    raw_cols = payload.get("milvus_collections")
    if isinstance(raw_cols, list):
        for item in raw_cols:
            if isinstance(item, str):
                _add_collection(item)

    int_generations: list[int] = []
    raw_generations = payload.get("vector_generations")
    if isinstance(raw_generations, list):
        for item in raw_generations:
            if isinstance(item, int) and not isinstance(item, bool):
                if item not in int_generations:
                    int_generations.append(item)
            elif isinstance(item, (list, tuple)) and len(item) >= 2:
                model_name = str(item[0]).strip()
                catalog_id = str(item[1]).strip()
                if model_name and catalog_id:
                    _add_collection(collection_name_for_model(model_name, catalog_id))

    delete_ops: list[tuple[str, str]] = []
    seen_ops: set[tuple[str, str]] = set()

    def _queue_delete(col: str, expr: str) -> None:
        op = (col.strip(), expr.strip())
        if op[0] and op[1] and op not in seen_ops:
            seen_ops.add(op)
            delete_ops.append(op)

    raw_targets = payload.get("milvus_targets")
    if isinstance(raw_targets, list) and raw_targets:
        for target in raw_targets:
            if not isinstance(target, dict):
                continue
            target_expr = _build_target_expr(target)
            if not target_expr:
                continue
            target_col = target.get("collection") or target.get("milvus_collection")
            if isinstance(target_col, str) and target_col.strip():
                _queue_delete(target_col, target_expr)
            else:
                for col in collections:
                    _queue_delete(col, target_expr)
    else:
        expr = _build_base_filter_expr(payload, int_generations)
        if collections and expr:
            for col in collections:
                _queue_delete(col, expr)

    for collection_name, expr in delete_ops:
        await delete_vectors_for_collection(collection_name, expr)

    store = get_object_storage()
    minio_uris = payload.get("minio_uris")
    if isinstance(minio_uris, list):
        for uri in minio_uris:
            if isinstance(uri, str) and uri.strip():
                await store.delete_object(uri.strip(), raise_on_error=True)

    minio_prefixes = payload.get("minio_prefixes")
    if isinstance(minio_prefixes, list):
        for prefix in minio_prefixes:
            if isinstance(prefix, str) and prefix.strip():
                cleaned_prefix = prefix.strip()
                if is_minio_uri(cleaned_prefix):
                    bucket, obj_prefix = parse_minio_uri(cleaned_prefix)
                    await store.delete_prefix(obj_prefix, bucket=bucket, raise_on_error=True)
                else:
                    await store.delete_prefix(cleaned_prefix, raise_on_error=True)

    logger.info(
        "异步资源清理事件处理完成",
        event_key=message.event_key,
        milvus_delete_ops=len(delete_ops),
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
