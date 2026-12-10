# 用户级会话实时事件总线：通过 Redis Pub/Sub（单进程/离线自动降级为内存扇出）向前端推送回复后异步合规拦截等迟到事件。

from __future__ import annotations

import asyncio
from collections.abc import Iterator
from contextlib import contextmanager, suppress
import json
from typing import Any

from redis.exceptions import RedisError

from app.core.logging import get_logger
from app.infra.redis import cache_key, get_blocking_redis, get_redis

logger = get_logger(__name__)

_CHANNEL_PREFIX = "thread-events"
_SUBSCRIBER_QUEUE_MAXSIZE = 64


def _channel_pattern() -> str:
    return cache_key(_CHANNEL_PREFIX, "*")


def _user_channel(user_id: int) -> str:
    return cache_key(_CHANNEL_PREFIX, str(user_id))


class ThreadEventBus:
    """将后台异步产出的会话事件（如回复后合规拦截卡片）实时推送给对应用户的在线前端连接。"""

    def __init__(self) -> None:
        self._subscribers: dict[int, set[asyncio.Queue[tuple[str, dict[str, Any]]]]] = {}
        self._redis_listening = False

    @contextmanager
    def subscribe(self, user_id: int) -> Iterator[asyncio.Queue[tuple[str, dict[str, Any]]]]:
        queue: asyncio.Queue[tuple[str, dict[str, Any]]] = asyncio.Queue(maxsize=_SUBSCRIBER_QUEUE_MAXSIZE)
        bucket = self._subscribers.setdefault(user_id, set())
        bucket.add(queue)
        try:
            yield queue
        finally:
            bucket.discard(queue)
            if not bucket:
                self._subscribers.pop(user_id, None)

    def _dispatch_local(self, user_id: int, event: str, data: dict[str, Any]) -> None:
        for queue in tuple(self._subscribers.get(user_id, ())):
            if queue.full():
                with suppress(asyncio.QueueEmpty):
                    queue.get_nowait()
            with suppress(asyncio.QueueFull):
                queue.put_nowait((event, data))

    async def publish(self, user_id: int, event: str, data: dict[str, Any]) -> None:
        """向指定用户发布事件；多 Worker 走 Redis Pub/Sub，未启监听或 Redis 降级时本地直推。"""
        payload = json.dumps({"user_id": user_id, "event": event, "data": data}, ensure_ascii=False)
        published_redis = False
        try:
            await get_redis().publish(_user_channel(user_id), payload)
            published_redis = True
        except RedisError:
            logger.debug("Redis 发布会话异步事件降级为本进程推送", user_id=user_id, event_name=event)
        except Exception:
            logger.debug("发布会话异步事件遇到异常，降级为本进程推送", user_id=user_id, event_name=event, exc_info=True)

        if not published_redis or not self._redis_listening:
            self._dispatch_local(user_id, event, data)

    async def listen(self) -> None:
        """后台订阅 Redis 模式通道，将跨进程会话异步事件分发到本进程在线 SSE 连接。"""
        pattern = _channel_pattern()
        while True:
            pubsub = None
            try:
                pubsub = get_blocking_redis().pubsub()
                await pubsub.psubscribe(pattern)
                self._redis_listening = True
                async for message in pubsub.listen():
                    if message.get("type") != "pmessage":
                        continue
                    raw = message.get("data")
                    if not isinstance(raw, str):
                        continue
                    try:
                        parsed = json.loads(raw)
                        user_id = int(parsed["user_id"])
                        event = str(parsed["event"])
                        data = parsed.get("data")
                    except (ValueError, KeyError, TypeError):
                        continue
                    if isinstance(data, dict) and event:
                        self._dispatch_local(user_id, event, data)
            except asyncio.CancelledError:
                raise
            except Exception:
                logger.warning("会话异步事件监听中断，稍后重连", exc_info=True)
            finally:
                self._redis_listening = False
                if pubsub is not None:
                    with suppress(Exception):
                        await pubsub.aclose()
            await asyncio.sleep(2)
