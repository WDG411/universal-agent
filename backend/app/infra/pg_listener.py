# 统一 PostgreSQL LISTEN/NOTIFY 监听基础设施：支持指数退避重连、取消安全、多通道复用与结构化日志。

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable, Sequence
import inspect
import re
from typing import Any

from psycopg import AsyncConnection

from app.core.config import settings
from app.core.logging import get_logger

logger = get_logger(__name__)

_CHANNEL_NAME_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")

NotifyCallback = Callable[[str, str], Awaitable[None] | None]
LifecycleCallback = Callable[[], Awaitable[None] | None]
ConnectFn = Callable[..., Awaitable[Any]]


def _validate_channel(channel: str) -> str:
    if not _CHANNEL_NAME_RE.match(channel):
        raise ValueError(f"非法的 PostgreSQL LISTEN 通道名: {channel!r}")
    return channel


async def _invoke(callback: Callable[..., Any] | None, *args: Any) -> None:
    if callback is None:
        return
    result = callback(*args)
    if inspect.isawaitable(result):
        await result


class PgListenLoop:
    """可复用的 PostgreSQL LISTEN/NOTIFY 常驻监听循环（指数退避重连 + 取消安全）。"""

    def __init__(
        self,
        channels: str | Sequence[str],
        on_notify: NotifyCallback,
        *,
        on_connect: LifecycleCallback | None = None,
        on_disconnect: LifecycleCallback | None = None,
        dsn: str | None = None,
        connect_timeout: int = 5,
        initial_backoff: float = 1.0,
        max_backoff: float = 30.0,
        backoff_factor: float = 2.0,
        label: str | None = None,
        connect_fn: ConnectFn | None = None,
    ) -> None:
        raw_channels = (channels,) if isinstance(channels, str) else tuple(channels)
        if not raw_channels:
            raise ValueError("PgListenLoop 至少需要一个 LISTEN 通道")
        self.channels: tuple[str, ...] = tuple(_validate_channel(ch) for ch in raw_channels)
        self._on_notify = on_notify
        self._on_connect = on_connect
        self._on_disconnect = on_disconnect
        self._dsn = dsn
        self.connect_timeout = connect_timeout
        self.initial_backoff = max(0.05, float(initial_backoff))
        self.max_backoff = max(self.initial_backoff, float(max_backoff))
        self.backoff_factor = max(1.0, float(backoff_factor))
        self.label = label or ",".join(self.channels)
        self._connect_fn: ConnectFn = connect_fn or AsyncConnection.connect

    def _resolve_dsn(self) -> str:
        return self._dsn if self._dsn is not None else settings.db.checkpoint_url

    async def run_forever(self) -> None:
        """建立并维持 PostgreSQL LISTEN 连接，断线后按指数退避重连，取消时安全退出。"""
        backoff = self.initial_backoff
        while True:
            connected = False
            try:
                async with await self._connect_fn(
                    self._resolve_dsn(),
                    autocommit=True,
                    connect_timeout=self.connect_timeout,
                ) as connection:
                    for channel in self.channels:
                        await connection.execute(f"LISTEN {channel}")
                    connected = True
                    await _invoke(self._on_connect)
                    backoff = self.initial_backoff
                    async for notice in connection.notifies():
                        channel = getattr(notice, "channel", self.channels[0])
                        payload = getattr(notice, "payload", "") or ""
                        await _invoke(self._on_notify, channel, payload)
            except asyncio.CancelledError:
                raise
            except Exception:
                logger.warning(
                    "PostgreSQL LISTEN 连接中断，将在退避后重连",
                    label=self.label,
                    channels=list(self.channels),
                    backoff_seconds=round(backoff, 2),
                    exc_info=True,
                )
            finally:
                if connected or self._on_disconnect is not None:
                    try:
                        await _invoke(self._on_disconnect)
                    except asyncio.CancelledError:
                        raise
                    except Exception:
                        logger.warning(
                            "PostgreSQL LISTEN 断连收尾回调失败",
                            label=self.label,
                            exc_info=True,
                        )
            await asyncio.sleep(backoff)
            backoff = min(backoff * self.backoff_factor, self.max_backoff)


class PgNotificationMux:
    """单连接多通道 PostgreSQL LISTEN/NOTIFY 复用路由器。"""

    def __init__(
        self,
        *,
        dsn: str | None = None,
        connect_timeout: int = 5,
        initial_backoff: float = 1.0,
        max_backoff: float = 30.0,
        backoff_factor: float = 2.0,
        label: str = "pg_notification_mux",
        connect_fn: ConnectFn | None = None,
    ) -> None:
        self._handlers: dict[str, list[NotifyCallback]] = {}
        self._connect_hooks: list[LifecycleCallback] = []
        self._disconnect_hooks: list[LifecycleCallback] = []
        self._dsn = dsn
        self._connect_timeout = connect_timeout
        self._initial_backoff = initial_backoff
        self._max_backoff = max_backoff
        self._backoff_factor = backoff_factor
        self._label = label
        self._connect_fn = connect_fn

    def register(
        self,
        channel: str,
        on_notify: NotifyCallback,
        *,
        on_connect: LifecycleCallback | None = None,
        on_disconnect: LifecycleCallback | None = None,
    ) -> None:
        validated = _validate_channel(channel)
        self._handlers.setdefault(validated, []).append(on_notify)
        if on_connect is not None:
            self._connect_hooks.append(on_connect)
        if on_disconnect is not None:
            self._disconnect_hooks.append(on_disconnect)

    async def _handle_notify(self, channel: str, payload: str) -> None:
        for handler in self._handlers.get(channel, ()):
            await _invoke(handler, channel, payload)

    async def _handle_connect(self) -> None:
        for hook in self._connect_hooks:
            await _invoke(hook)

    async def _handle_disconnect(self) -> None:
        for hook in self._disconnect_hooks:
            await _invoke(hook)

    async def run_forever(self) -> None:
        loop = PgListenLoop(
            channels=tuple(self._handlers.keys()),
            on_notify=self._handle_notify,
            on_connect=self._handle_connect if self._connect_hooks else None,
            on_disconnect=self._handle_disconnect if self._disconnect_hooks else None,
            dsn=self._dsn,
            connect_timeout=self._connect_timeout,
            initial_backoff=self._initial_backoff,
            max_backoff=self._max_backoff,
            backoff_factor=self._backoff_factor,
            label=self._label,
            connect_fn=self._connect_fn,
        )
        await loop.run_forever()


__all__ = [
    "PgListenLoop",
    "PgNotificationMux",
]
