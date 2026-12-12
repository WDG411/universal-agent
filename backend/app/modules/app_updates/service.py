# 安卓客户端发版领域服务与广播中心：负责 Webhook 密钥校验、Redis 持久化兜底、跨实例 Pub/Sub 同步与 SSE 订阅状态管理。

from __future__ import annotations

import asyncio
from collections.abc import Iterator
from contextlib import contextmanager, suppress
import hmac
import json
from urllib.parse import urlparse

from pydantic import BaseModel, Field, field_validator

from app.core.config import settings
from app.core.exceptions import ApplicationError, UnauthorizedError
from app.core.logging import get_logger
from app.infra.redis import cache_key, get_blocking_redis, get_redis

logger = get_logger(__name__)

_REDIS_RELEASE_TTL_SECONDS = 30 * 86400
_PUBSUB_RECONNECT_DELAY_SECONDS = 2.0
_ALLOWED_APK_HOSTS = frozenset({
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
})


class DeploySecretUnconfiguredError(ApplicationError):
    """503 服务端未配置 DEPLOY_SECRET。"""

    status_code = 503
    code = "DEPLOY_SECRET_UNCONFIGURED"
    message = "服务端未配置 DEPLOY_SECRET"


class WebhookSecretInvalidError(UnauthorizedError):
    """401 Webhook 密钥校验失败。"""

    status_code = 401
    code = "INVALID_WEBHOOK_SECRET"
    message = "Webhook 密钥校验失败"


class AndroidReleasePayload(BaseModel):
    """GitHub Actions 构建产物发布元数据。"""

    build_number: int = Field(ge=1)
    version_name: str = Field(min_length=1, max_length=64)
    title: str = Field(min_length=1, max_length=160)
    notes: str = Field(default="", max_length=4000)
    apk_url: str = Field(min_length=1, max_length=1024)
    apk_size_bytes: int = Field(default=0, ge=0)
    sha: str = Field(default="", max_length=64)
    published_at: str = Field(default="", max_length=64)

    @field_validator("apk_url")
    @classmethod
    def _validate_apk_url(cls, value: str) -> str:
        cleaned = value.strip()
        parsed = urlparse(cleaned)
        host = (parsed.hostname or "").lower()
        if parsed.scheme != "https" or host not in _ALLOWED_APK_HOSTS:
            raise ValueError("apk_url 必须为受信任 GitHub HTTPS 下载地址")
        return cleaned


class AndroidReleaseWebhookResponse(BaseModel):
    ok: bool = True
    build_number: int
    subscribers: int


class AndroidReleaseHub:
    """跨实例 SSE 广播中心：通过 Redis 持久化 + Pub/Sub 通道同步多副本内存快照并实时唤醒本进程 SSE。"""

    def __init__(self) -> None:
        self._latest: AndroidReleasePayload | None = None
        self._subscribers: set[asyncio.Event] = set()
        self._listen_task: asyncio.Task[None] | None = None
        self._redis_listening: bool = False

    def _redis_key(self) -> str:
        return cache_key("app", "android_release", "latest")

    def _pubsub_channel(self) -> str:
        return cache_key("app", "android_release", "updated")

    def _wake_local_subscribers(self) -> None:
        for event in list(self._subscribers):
            event.set()

    def _apply_remote_release(self, release: AndroidReleasePayload) -> bool:
        if self._latest == release:
            return False
        self._latest = release
        self._wake_local_subscribers()
        return True

    async def _refresh_from_redis(self) -> AndroidReleasePayload | None:
        try:
            raw = await get_redis().get(self._redis_key())
            if raw:
                if isinstance(raw, bytes):
                    raw = raw.decode("utf-8")
                release = AndroidReleasePayload.model_validate(json.loads(raw))
                self._apply_remote_release(release)
                return self._latest
        except Exception as exc:  # noqa: BLE001
            logger.debug("读取 Redis 安卓最新版本失败，回退内存态: %s", exc)
        return self._latest

    async def get_latest(self) -> AndroidReleasePayload | None:
        # 仅当 Redis Pub/Sub 监听健康在线且本地已有快照时直接命中内存；否则回源 Redis 防止多实例返回陈旧快照。
        if self._redis_listening and self._latest is not None:
            return self._latest
        return await self._refresh_from_redis()

    async def publish(self, release: AndroidReleasePayload) -> int:
        self._latest = release
        raw_json = release.model_dump_json()
        try:
            redis_client = get_redis()
            await redis_client.set(
                self._redis_key(),
                raw_json,
                ex=_REDIS_RELEASE_TTL_SECONDS,
            )
            await redis_client.publish(self._pubsub_channel(), raw_json)
        except Exception as exc:  # noqa: BLE001
            logger.warning("写入或广播 Redis 安卓最新版本失败，已仅保留本进程态: %s", exc)

        self._wake_local_subscribers()
        return len(self._subscribers)

    async def listen(self) -> None:
        """后台订阅 Redis Pub/Sub 更新通道，跨实例刷新 self._latest 并唤醒本进程 SSE 订阅者。"""
        channel = self._pubsub_channel()
        while True:
            pubsub = None
            try:
                pubsub = get_blocking_redis().pubsub()
                await pubsub.subscribe(channel)
                self._redis_listening = True
                # 建连或重连后回源补齐断连窗口内的最新发版
                await self._refresh_from_redis()
                async for message in pubsub.listen():
                    if message.get("type") != "message":
                        continue
                    raw = message.get("data")
                    if isinstance(raw, bytes):
                        raw = raw.decode("utf-8", errors="ignore")
                    if not isinstance(raw, str) or not raw:
                        continue
                    try:
                        release = AndroidReleasePayload.model_validate(json.loads(raw))
                    except Exception:  # noqa: BLE001
                        logger.warning("忽略格式非法的安卓发版 Pub/Sub 消息", exc_info=True)
                        continue
                    self._apply_remote_release(release)
            except asyncio.CancelledError:
                raise
            except Exception:
                logger.warning("安卓发版 Redis Pub/Sub 监听中断，稍后重连", channel=channel, exc_info=True)
            finally:
                self._redis_listening = False
                if pubsub is not None:
                    with suppress(Exception):
                        await pubsub.aclose()
            await asyncio.sleep(_PUBSUB_RECONNECT_DELAY_SECONDS)

    async def start(self) -> None:
        """启动后台 Redis Pub/Sub 跨实例发版监听任务（幂等）。"""
        if self._listen_task is None or self._listen_task.done():
            self._listen_task = asyncio.create_task(self.listen(), name="android_release_hub_pubsub")

    async def stop(self) -> None:
        """停止后台 Redis Pub/Sub 监听任务并清理监听状态。"""
        task = self._listen_task
        self._listen_task = None
        if task is not None:
            task.cancel()
            with suppress(asyncio.CancelledError):
                await task
        self._redis_listening = False

    @contextmanager
    def subscribe(self) -> Iterator[asyncio.Event]:
        pending = asyncio.Event()
        self._subscribers.add(pending)
        try:
            yield pending
        finally:
            self._subscribers.discard(pending)

    def reset(self) -> None:
        self._latest = None
        self._subscribers.clear()
        self._redis_listening = False


class AndroidReleaseService:
    """安卓发布业务服务：封装 Webhook 鉴权、版本广播与查询用例。"""

    def __init__(self, hub: AndroidReleaseHub) -> None:
        self.hub = hub

    async def receive_webhook(
        self,
        payload: AndroidReleasePayload,
        provided_secret: str | None,
    ) -> AndroidReleaseWebhookResponse:
        expected = settings.deploy_secret
        if not expected:
            raise DeploySecretUnconfiguredError()
        if not provided_secret or not hmac.compare_digest(provided_secret.strip(), expected):
            raise WebhookSecretInvalidError()

        subscribers = await self.hub.publish(payload)
        logger.info(
            "收到安卓新版本发布通知",
            build_number=payload.build_number,
            version_name=payload.version_name,
            subscribers=subscribers,
        )
        return AndroidReleaseWebhookResponse(
            ok=True,
            build_number=payload.build_number,
            subscribers=subscribers,
        )

    async def get_latest(self) -> AndroidReleasePayload | None:
        return await self.hub.get_latest()

    @contextmanager
    def subscribe(self) -> Iterator[asyncio.Event]:
        with self.hub.subscribe() as pending:
            yield pending


release_hub = AndroidReleaseHub()
release_service = AndroidReleaseService(release_hub)

__all__ = [
    "AndroidReleaseHub",
    "AndroidReleasePayload",
    "AndroidReleaseService",
    "AndroidReleaseWebhookResponse",
    "DeploySecretUnconfiguredError",
    "WebhookSecretInvalidError",
    "release_hub",
    "release_service",
]
