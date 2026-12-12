# 会话独占执行权守卫：支持基于 Redis 的跨进程分布式锁（带 TTL 自动续期与租约失效传播）与单进程内存实现。

from __future__ import annotations

import asyncio
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager, suppress
import time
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


class RunLeaseLostError(ApplicationError):
    """会话执行锁已过期或被新请求接管，禁止旧持有者继续写入。"""

    def __init__(self, message: str = "会话执行锁已失效，操作已中止") -> None:
        super().__init__(message, code="RUN_LEASE_LOST", status_code=409)


class RunLease:
    """单次会话执行权的活跃租约句柄，用于向执行体和持久化边界传播锁失效状态。"""

    def __init__(self, thread_id: UUID, token: str, *, ttl_seconds: float) -> None:
        self.thread_id = thread_id
        self.token = token
        self._ttl_seconds = ttl_seconds
        self._deadline = time.monotonic() + ttl_seconds
        self.lost = asyncio.Event()
        self.reason: str | None = None

    def extend(self, ttl_seconds: float | None = None) -> None:
        if not self.lost.is_set():
            self._deadline = time.monotonic() + (ttl_seconds or self._ttl_seconds)

    def mark_lost(self, reason: str) -> None:
        if not self.lost.is_set():
            self.reason = reason
            self.lost.set()

    @property
    def is_valid(self) -> bool:
        if self.lost.is_set():
            return False
        if time.monotonic() >= self._deadline:
            self.mark_lost("会话执行锁租约已到期")
            return False
        return True

    def ensure_valid(self) -> None:
        if not self.is_valid:
            raise RunLeaseLostError(self.reason or "会话执行锁已失效，操作已中止")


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

    async def is_active(self, thread_id: UUID) -> bool:
        return thread_id in self._owners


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
        renewed = await get_redis().eval(_RENEW_SCRIPT, 1, self._key(thread_id), token, str(ttl_ms))
        return bool(renewed)

    async def release(self, thread_id: UUID, token: str) -> None:
        try:
            await get_redis().eval(_RELEASE_SCRIPT, 1, self._key(thread_id), token)
        except RedisError:
            logger.warning("会话分布式锁释放失败，等待 TTL 自动过期", thread_id=str(thread_id), exc_info=True)

    async def is_active(self, thread_id: UUID) -> bool:
        try:
            return bool(await get_redis().exists(self._key(thread_id)))
        except RedisError:
            # Redis 暂不可达时保守视为活跃，避免维护任务误回收正在执行的会话。
            logger.warning("查询会话分布式锁活跃状态失败，保守跳过回收", thread_id=str(thread_id), exc_info=True)
            return True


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

    async def is_active(self, thread_id: UUID) -> bool:
        checker = getattr(self._backend, "is_active", None)
        if callable(checker):
            return bool(await checker(thread_id))
        return False

    async def _heartbeat(self, lease: RunLease) -> None:
        while not lease.lost.is_set():
            await asyncio.sleep(self._renew_interval_seconds)
            if not lease.is_valid:
                logger.warning("会话分布式锁已超过已确认租期，标记失效", thread_id=str(lease.thread_id))
                return
            try:
                still_owned = await self._backend.renew(lease.thread_id, lease.token, self._ttl_seconds)
            except RedisError:
                # Redis 暂时不可达时不延长租期，仅允许在最后一次确认的 TTL 到期前继续运行。
                if not lease.is_valid:
                    logger.warning("会话分布式锁续期连续失败且原租约已到期", thread_id=str(lease.thread_id))
                    return
                logger.warning("会话分布式锁续期暂遇异常，将在原租约到期前重试", thread_id=str(lease.thread_id), exc_info=True)
                continue
            except Exception as exc:  # noqa: BLE001
                lease.mark_lost(f"会话执行锁续期异常：{type(exc).__name__}")
                logger.warning(
                    "会话分布式锁续期发生未预期异常，标记租约失效并停止续期",
                    thread_id=str(lease.thread_id),
                    exc_info=True,
                )
                return
            if still_owned:
                lease.extend(self._ttl_seconds)
            else:
                lease.mark_lost("会话执行锁已失去所有权")
                logger.warning("会话分布式锁已失去所有权，停止续期并通知执行体", thread_id=str(lease.thread_id))
                return

    @asynccontextmanager
    async def reserve(self, thread_id: UUID) -> AsyncIterator[RunLease]:
        token = uuid4().hex
        if not await self._backend.acquire(thread_id, token, self._ttl_seconds):
            raise ThreadBusyError()
        lease = RunLease(thread_id, token, ttl_seconds=self._ttl_seconds)
        renew_task = asyncio.create_task(self._heartbeat(lease))
        try:
            yield lease
        finally:
            renew_task.cancel()
            with suppress(asyncio.CancelledError):
                await renew_task
            try:
                with move_on_after(3, shield=True):
                    await self._backend.release(thread_id, token)
            except Exception:  # noqa: BLE001
                logger.warning("释放会话执行锁发生异常，等待 TTL 自动过期", thread_id=str(thread_id), exc_info=True)
