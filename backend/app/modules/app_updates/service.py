# 安卓客户端发版领域服务与广播中心：负责 Webhook 密钥校验、Redis 持久化兜底与 SSE 订阅状态管理。

from __future__ import annotations

import asyncio
from collections.abc import Iterator
from contextlib import contextmanager
import hmac
import json
from urllib.parse import urlparse

from pydantic import BaseModel, Field, field_validator

from app.core.config import settings
from app.core.exceptions import ApplicationError, UnauthorizedError
from app.core.logging import get_logger
from app.infra.redis import cache_key, get_redis

logger = get_logger(__name__)

_REDIS_RELEASE_TTL_SECONDS = 30 * 86400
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
    """进程内 SSE 广播中心 + Redis 持久化兜底，确保重启后仍可返回最新版本。"""

    def __init__(self) -> None:
        self._latest: AndroidReleasePayload | None = None
        self._subscribers: set[asyncio.Event] = set()

    def _redis_key(self) -> str:
        return cache_key("app", "android_release", "latest")

    async def get_latest(self) -> AndroidReleasePayload | None:
        if self._latest is not None:
            return self._latest
        try:
            raw = await get_redis().get(self._redis_key())
            if raw:
                self._latest = AndroidReleasePayload.model_validate(json.loads(raw))
                return self._latest
        except Exception as exc:  # noqa: BLE001
            logger.debug("读取 Redis 安卓最新版本失败，回退内存态: %s", exc)
        return self._latest

    async def publish(self, release: AndroidReleasePayload) -> int:
        self._latest = release
        try:
            await get_redis().set(
                self._redis_key(),
                release.model_dump_json(),
                ex=_REDIS_RELEASE_TTL_SECONDS,
            )
        except Exception as exc:  # noqa: BLE001
            logger.warning("写入 Redis 安卓最新版本失败，已仅保留内存态: %s", exc)

        for event in list(self._subscribers):
            event.set()
        return len(self._subscribers)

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
