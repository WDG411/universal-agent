# 会话独占执行权守卫：支持基于 Redis 的跨进程分布式锁（带 TTL 自动续期）与单进程内存实现。

from __future__ import annotations

import asyncio
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager, suppress
from typing import Protocol
from uuid import UUID, uuid4

from anyio import move_on_after
from redis.exceptions import RedisError

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.redis import get_redis

from .exceptions import ThreadBusyError

logger = get_logger(__name__)

_RENEW_SCRIPT = """
if redis.call('GET', KEYS[1]) == ARGV[1] then
    return redis.call('PEXPIRE', KEYS[1], ARGV[2])
end
return 0
"""

_RELEASE_SCRIPT = """
if redis.call('GET', KEYS[1]) == ARGV[1] then
    return redis.call('DEL', KEYS[1])
end
return 0
"""


class RunGateBackend(Protocol):
    """会话互斥锁后端协议。"""

    async def acquire(self, thread_id: UUID, token: str, ttl_seconds: float) -> bool: ...
    async def renew(self, thread_id: UUID, token: str, ttl_seconds: float) -> bool: ...
    async def release(self, thread_id: UUID, token: str) -> None: ...


class InMemoryRunGateBackend:
    """进程内内存锁后端，供无 Redis 依赖的单元测试使用。"""

    def __init__(self) -> None:
        self._owners: dict[UUID, str] = {}

    async def acquire(self, thread_id: UUID, token: str, ttl_seconds: float) -> bool:
        if thread_id in self._owners:
            return False
        self._owners[thread_id] = token
        return True

    async def renew(self, thread_id: UUID, token: str, ttl_seconds: float) -> bool:
        return self._owners.get(thread_id) == token

    async def release(self, thread_id: UUID, token: str) -> None:
        if self._owners.get(thread_id) == token:
            del self._owners[thread_id]


class RedisRunGateBackend:
    """基于 Redis 的跨进程分布式锁后端（SET NX PX + Lua 原子续期与安全释放）。"""

    @staticmethod
    def _key(thread_id: UUID) -> str:
        return f"{settings.redis.key_prefix}:run-gate:{thread_id}"

    async def acquire(self, thread_id: UUID, token: str, ttl_seconds: float) -> bool:
        ttl_ms = max(1_000, int(ttl_seconds * 1000))
        try:
            acquired = await get_redis().set(self._key(thread_id), token, nx=True, px=ttl_ms)
            return bool(acquired)
        except RedisError as exc:
            raise ApplicationError(
                "会话执行锁服务暂不可用，请稍后重试",
                code="RUN_GATE_UNAVAILABLE",
                status_code=503,
            ) from exc

    async def renew(self, thread_id: UUID, token: str, ttl_seconds: float) -> bool:
        ttl_ms = max(1_000, int(ttl_seconds * 1000))
        try:
            renewed = await get_redis().eval(_RENEW_SCRIPT, 1, self._key(thread_id), token, str(ttl_ms))
            return bool(renewed)
        except RedisError:
            logger.warning("会话分布式锁续期失败", thread_id=str(thread_id), exc_info=True)
            return True

    async def release(self, thread_id: UUID, token: str) -> None:
        try:
            await get_redis().eval(_RELEASE_SCRIPT, 1, self._key(thread_id), token)
        except RedisError:
            logger.warning("会话分布式锁释放失败，等待 TTL 自动过期", thread_id=str(thread_id), exc_info=True)


class RunGate:
    """限制同一会话在多 Worker 部署下同时仅运行一条发送、恢复或删除操作。"""

    def __init__(
        self,
        backend: RunGateBackend | None = None,
        *,
        ttl_seconds: float = 60.0,
        renew_interval_seconds: float = 20.0,
    ) -> None:
        if renew_interval_seconds <= 0 or renew_interval_seconds >= ttl_seconds:
            raise ValueError("renew_interval_seconds 必须大于 0 且小于 ttl_seconds")
        self._backend: RunGateBackend = backend or InMemoryRunGateBackend()
        self._ttl_seconds = ttl_seconds
        self._renew_interval_seconds = renew_interval_seconds

    async def _heartbeat(self, thread_id: UUID, token: str) -> None:
        while True:
            await asyncio.sleep(self._renew_interval_seconds)
            still_owned = await self._backend.renew(thread_id, token, self._ttl_seconds)
            if not still_owned:
                logger.warning("会话分布式锁已失去所有权，停止续期", thread_id=str(thread_id))
                return

    @asynccontextmanager
    async def reserve(self, thread_id: UUID) -> AsyncIterator[None]:
        token = uuid4().hex
        if not await self._backend.acquire(thread_id, token, self._ttl_seconds):
            raise ThreadBusyError()
        renew_task = asyncio.create_task(self._heartbeat(thread_id, token))
        try:
            yield
        finally:
            renew_task.cancel()
            with suppress(asyncio.CancelledError):
                await renew_task
            with move_on_after(3, shield=True):
                await self._backend.release(thread_id, token)
