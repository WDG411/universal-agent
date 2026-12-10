# 安卓客户端发布 Webhook 与 SSE 实时推送：接收 GitHub Actions 构建完成事件并秒级推送给在线客户端。

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, Iterator
from contextlib import aclosing, contextmanager
import hmac
import json
from urllib.parse import urlparse

from fastapi import APIRouter, Depends, Header, HTTPException, Request
from fastapi.sse import EventSourceResponse, ServerSentEvent
from pydantic import BaseModel, Field, field_validator

from app.core.config import load_merged_env
from app.core.logging import get_logger
from app.infra.redis import cache_key, get_redis
from app.modules.auth.deps import get_current_user, get_stream_identity
from app.modules.auth.models import User
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import guarded_stream

logger = get_logger(__name__)

router = APIRouter(prefix="/api/app/android-release", tags=["客户端更新"])

_REDIS_RELEASE_TTL_SECONDS = 30 * 86400
_ALLOWED_APK_HOSTS = frozenset({
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
})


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


release_hub = AndroidReleaseHub()


def _configured_webhook_secret() -> str:
    return load_merged_env().get("ANDROID_RELEASE_WEBHOOK_SECRET", "").strip()


@router.post(
    "/webhook",
    response_model=AndroidReleaseWebhookResponse,
    summary="接收 GitHub Actions 安卓构建完成 Webhook",
)
async def receive_android_release_webhook(
    payload: AndroidReleasePayload,
    x_webhook_secret: str | None = Header(default=None, alias="X-Webhook-Secret"),
) -> AndroidReleaseWebhookResponse:
    expected = _configured_webhook_secret()
    if not expected:
        raise HTTPException(
            status_code=503,
            detail="服务端未配置 ANDROID_RELEASE_WEBHOOK_SECRET",
        )
    if not x_webhook_secret or not hmac.compare_digest(x_webhook_secret.strip(), expected):
        raise HTTPException(status_code=401, detail="Webhook 密钥校验失败")

    subscribers = await release_hub.publish(payload)
    logger.info(
        "收到安卓新版本发布通知: build=%s version=%s subscribers=%s",
        payload.build_number,
        payload.version_name,
        subscribers,
    )
    return AndroidReleaseWebhookResponse(
        ok=True,
        build_number=payload.build_number,
        subscribers=subscribers,
    )


@router.get(
    "/latest",
    response_model=AndroidReleasePayload | None,
    summary="查询最新安卓构建版本",
)
async def get_latest_android_release(
    _current_user: User = Depends(get_current_user),
) -> AndroidReleasePayload | None:
    return await release_hub.get_latest()


@router.get(
    "/events",
    response_class=EventSourceResponse,
    summary="订阅安卓新版本实时推送",
)
async def subscribe_android_release_events(
    request: Request,
    identity: AccessIdentity = Depends(get_stream_identity),
) -> AsyncGenerator[ServerSentEvent, None]:
    async def notifications() -> AsyncGenerator[ServerSentEvent, None]:
        with release_hub.subscribe() as pending:
            latest = await release_hub.get_latest()
            if latest is not None:
                yield ServerSentEvent(event="release", data=latest.model_dump())
            else:
                yield ServerSentEvent(event="ready", data={})

            while True:
                try:
                    await asyncio.wait_for(pending.wait(), timeout=25.0)
                except TimeoutError:
                    yield ServerSentEvent(comment="keepalive")
                    continue
                pending.clear()
                current = await release_hub.get_latest()
                if current is not None:
                    yield ServerSentEvent(event="release", data=current.model_dump())

    async with aclosing(guarded_stream(notifications(), identity, request.app.state.session_revocations)) as stream:
        async for event in stream:
            yield event
