# 关键写接口幂等防重（Idempotency-Key）：防止弱网重试或双击导致重复创建资源。

from collections.abc import Awaitable, Callable
import json
from typing import Any, TypeVar

from fastapi import Header
from pydantic import BaseModel
from redis.exceptions import RedisError

from app.core.exceptions import ConflictError
from app.core.logging import get_logger
from app.infra.redis import get_redis, idempotency_cache_key

logger = get_logger(__name__)

TModel = TypeVar("TModel", bound=BaseModel)

IDEMPOTENCY_PENDING_TTL_SECONDS = 60
IDEMPOTENCY_RESULT_TTL_SECONDS = 300
MAX_IDEMPOTENCY_KEY_LENGTH = 128


def optional_idempotency_key(
    idempotency_key: str | None = Header(default=None, alias="Idempotency-Key"),
) -> str | None:
    """FastAPI 依赖：提取并规范化可选的 Idempotency-Key 请求头。"""
    if idempotency_key is None:
        return None
    cleaned = idempotency_key.strip()
    if not cleaned:
        return None
    return cleaned[:MAX_IDEMPOTENCY_KEY_LENGTH]


async def run_idempotent(
    *,
    scope: str,
    actor_id: object,
    key: str | None,
    response_model: type[TModel],
    action: Callable[[], Awaitable[TModel]],
) -> TModel:
    """按 (scope, actor_id, Idempotency-Key) 执行幂等写操作。

    - 未传 Idempotency-Key：直接执行 action，零额外开销；
    - 首次请求：原子占位 pending -> 执行成功后缓存结果 5 分钟 -> 失败自动释放占位允许重试；
    - 并发重复请求：若仍在处理中返回 409 IDEMPOTENCY_IN_PROGRESS；若已完成直接返回首次结果；
    - Redis 不可达：自动降级为直接执行 action，不阻塞核心业务写入。
    """
    if not key:
        return await action()

    redis_key = idempotency_cache_key(scope, actor_id, key)
    pending_payload = json.dumps({"state": "pending"})

    try:
        claimed = await get_redis().set(
            redis_key, pending_payload, nx=True, ex=IDEMPOTENCY_PENDING_TTL_SECONDS,
        )
    except RedisError:
        logger.warning("Redis 幂等占位降级放行", scope=scope, actor_id=str(actor_id))
        return await action()

    if not claimed:
        try:
            existing_raw = await get_redis().get(redis_key)
        except RedisError:
            logger.warning("Redis 幂等回读降级放行", scope=scope, actor_id=str(actor_id))
            return await action()

        if existing_raw:
            try:
                existing: dict[str, Any] = json.loads(existing_raw)
            except (ValueError, TypeError):
                existing = {}
            if existing.get("state") == "done" and "result" in existing:
                return response_model.model_validate(existing["result"])
        raise ConflictError("相同请求正在处理中，请勿重复提交", code="IDEMPOTENCY_IN_PROGRESS")

    try:
        result = await action()
    except Exception:
        try:
            await get_redis().delete(redis_key)
        except RedisError:
            logger.debug("Redis 幂等占位清理降级", scope=scope, actor_id=str(actor_id))
        raise

    done_payload = json.dumps(
        {"state": "done", "result": result.model_dump(mode="json")},
        ensure_ascii=False,
    )
    try:
        await get_redis().set(redis_key, done_payload, ex=IDEMPOTENCY_RESULT_TTL_SECONDS)
    except RedisError:
        logger.debug("Redis 幂等结果回写降级", scope=scope, actor_id=str(actor_id))
    return result
