# 安卓客户端发布 Webhook 与 SSE 实时推送路由：仅负责 HTTP 鉴权、参数绑定与流式编码，业务逻辑下沉至 service.py。

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from contextlib import aclosing

from fastapi import APIRouter, Depends, Header, Request
from fastapi.sse import EventSourceResponse, ServerSentEvent

from app.modules.auth.deps import get_current_user, get_stream_identity
from app.modules.auth.models import User
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import guarded_stream

from .service import (
    AndroidReleaseHub,
    AndroidReleasePayload,
    AndroidReleaseWebhookResponse,
    release_hub,
    release_service,
)

router = APIRouter(prefix="/api/app/android-release", tags=["客户端更新"])


@router.post(
    "/webhook",
    response_model=AndroidReleaseWebhookResponse,
    summary="接收 GitHub Actions 安卓构建完成 Webhook",
)
async def receive_android_release_webhook(
    payload: AndroidReleasePayload,
    x_webhook_secret: str | None = Header(default=None, alias="X-Webhook-Secret"),
) -> AndroidReleaseWebhookResponse:
    return await release_service.receive_webhook(payload, x_webhook_secret)


@router.get(
    "/latest",
    response_model=AndroidReleasePayload | None,
    summary="查询最新安卓构建版本",
)
async def get_latest_android_release(
    _current_user: User = Depends(get_current_user),
) -> AndroidReleasePayload | None:
    return await release_service.get_latest()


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
        with release_service.subscribe() as pending:
            latest = await release_service.get_latest()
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
                current = await release_service.get_latest()
                if current is not None:
                    yield ServerSentEvent(event="release", data=current.model_dump())

    async with aclosing(guarded_stream(notifications(), identity, request.app.state.session_revocations)) as stream:
        async for event in stream:
            yield event


__all__ = [
    "AndroidReleaseHub",
    "AndroidReleasePayload",
    "AndroidReleaseWebhookResponse",
    "release_hub",
    "release_service",
    "router",
]
