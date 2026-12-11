# 对话 SSE 断线续传缓冲：使用 Redis Streams 短时保存 RunEvent，支持携带 Last-Event-ID 无感补拉。

import asyncio
from collections.abc import AsyncGenerator
import json
import time
from uuid import UUID

from redis.exceptions import RedisError
from sqlalchemy import select

from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.redis import cache_key, get_blocking_redis, get_redis
from app.modules.conversations.models import ChatThread

from .repository import RunAttempt

logger = get_logger(__name__)

RUN_STREAM_TTL_SECONDS = 600
RUN_STREAM_MAXLEN = 2000
REPLAY_BLOCK_MS = 2000
REPLAY_IDLE_TIMEOUT_SECONDS = 20


def run_stream_key(run_id_hex: str) -> str:
    return cache_key("run", "stream", run_id_hex)


def run_meta_key(run_id_hex: str) -> str:
    return cache_key("run", "meta", run_id_hex)


def normalize_run_id_hex(run_id: str) -> str | None:
    """将带连字符或 32 位 hex 的 run_id 统一规范为 32 位小写 hex；非法时返回 None。"""
    try:
        return UUID(run_id).hex
    except (ValueError, TypeError, AttributeError):
        return None


async def register_run_meta(run_id_hex: str, *, user_id: int, thread_id: UUID) -> None:
    """记录本次 run 的归属用户与会话 ID，供断线续传快速鉴权（失败静默降级）。"""
    payload = json.dumps({"user_id": user_id, "thread_id": str(thread_id)})
    try:
        await get_redis().set(run_meta_key(run_id_hex), payload, ex=RUN_STREAM_TTL_SECONDS)
    except RedisError:
        logger.debug("Redis 写入 run 元信息降级", run_id=run_id_hex)


async def verify_run_owner(run_id: str, user_id: int) -> str | None:
    """校验 run_id 是否属于 user_id；通过返回规范化 run_id_hex，否则返回 None。"""
    run_id_hex = normalize_run_id_hex(run_id)
    if run_id_hex is None:
        return None

    # 1. 优先查 Redis 热元信息
    try:
        raw = await get_redis().get(run_meta_key(run_id_hex))
        if raw:
            meta = json.loads(raw)
            if int(meta.get("user_id", -1)) == user_id:
                return run_id_hex
            return None
    except (RedisError, ValueError, TypeError):
        pass

    # 2. 回源 PostgreSQL 校验 RunAttempt -> ChatThread 归属
    try:
        run_uuid = UUID(run_id_hex)
        async with open_session() as session:
            owner_id = await session.scalar(
                select(ChatThread.user_id)
                .join(RunAttempt, RunAttempt.thread_id == ChatThread.id)
                .where(RunAttempt.id == run_uuid)
            )
        if owner_id == user_id:
            return run_id_hex
    except Exception:
        logger.debug("回源校验 run 归属失败", run_id=run_id_hex, exc_info=True)
    return None


async def append_run_event(run_id_hex: str, event: str, raw_data: str) -> str | None:
    """向 Redis Stream 追加单条 SSE 事件并返回 Stream Entry ID；Redis 异常时静默降级返回 None。"""
    key = run_stream_key(run_id_hex)
    try:
        pipe = get_redis().pipeline(transaction=False)
        pipe.xadd(
            key,
            {"event": event, "data": raw_data},
            maxlen=RUN_STREAM_MAXLEN,
            approximate=True,
        )
        pipe.expire(key, RUN_STREAM_TTL_SECONDS)
        results = await pipe.execute()
        entry_id = results[0] if results else None
        return str(entry_id) if entry_id is not None else None
    except RedisError:
        logger.debug("Redis Stream 追加对话事件降级", run_id=run_id_hex, event_name=event)
        return None


async def _is_run_still_running(run_id_hex: str) -> bool:
    try:
        run_uuid = UUID(run_id_hex)
        async with open_session() as session:
            status = await session.scalar(select(RunAttempt.status).where(RunAttempt.id == run_uuid))
        return status == "running"
    except Exception:
        return False


async def replay_run_events(
    run_id_hex: str,
    *,
    last_event_id: str | None = None,
    block_ms: int = REPLAY_BLOCK_MS,
    idle_timeout_seconds: float = REPLAY_IDLE_TIMEOUT_SECONDS,
) -> AsyncGenerator[tuple[str, str, str], None]:
    """从 Redis Stream 增量补拉 last_event_id 之后的事件，直到收到 done 或空闲超时。"""
    key = run_stream_key(run_id_hex)
    cursor = (last_event_id or "").strip() or "0-0"
    last_activity = time.monotonic()

    while True:
        try:
            response = await get_blocking_redis().xread({key: cursor}, count=100, block=block_ms)
        except RedisError:
            logger.warning("Redis Stream 断线续传读取中断", run_id=run_id_hex)
            return

        if response:
            last_activity = time.monotonic()
            for _stream_name, entries in response:
                for entry_id, fields in entries:
                    cursor = str(entry_id)
                    event_name = fields.get("event", "")
                    raw_data = fields.get("data", "{}")
                    if not event_name:
                        continue
                    yield cursor, event_name, raw_data
                    if event_name == "done":
                        return
            continue

        # 本轮阻塞无新事件：超过空闲阈值或任务已非 running 时结束续传
        elapsed = time.monotonic() - last_activity
        if elapsed >= idle_timeout_seconds:
            return
        if elapsed >= 4.0 and not await _is_run_still_running(run_id_hex):
            # 再做一次非阻塞补读，避免漏掉刚落盘的 done 帧
            try:
                tail = await get_blocking_redis().xread({key: cursor}, count=100, block=10)
            except RedisError:
                return
            if tail:
                for _stream_name, entries in tail:
                    for entry_id, fields in entries:
                        cursor = str(entry_id)
                        event_name = fields.get("event", "")
                        raw_data = fields.get("data", "{}")
                        if event_name:
                            yield cursor, event_name, raw_data
                            if event_name == "done":
                                return
            return
        await asyncio.sleep(0)
