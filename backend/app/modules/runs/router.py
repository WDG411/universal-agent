# 对话 HTTP 边界。依赖阶段完成鉴权和前置检查，路由只将公开 RunEvent 编码为 SSE，写入 Redis Stream 支持断线续传，并提供用户级异步合规通知订阅。

import asyncio
from collections.abc import AsyncGenerator
from contextlib import aclosing
from dataclasses import dataclass
import json

from fastapi import APIRouter, Depends, Header, Query, Request
from fastapi.sse import EventSourceResponse, ServerSentEvent

from app.core.config import settings
from app.core.exceptions import NotFoundError
from app.infra.redis import enforce_rate_limit
from app.modules.auth.deps import get_stream_identity
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import SessionRevocations, guarded_stream
from app.modules.conversations.models import ChatThread
from app.modules.conversations.service import ChatThreadService

from .engine.execution import RunExecution
from .schemas import ChatResumeRequest, ChatStreamRequest
from .service import ChatService
from .stream_buffer import append_run_event, register_run_meta, replay_run_events, verify_run_owner
from .thread_events import ThreadEventBus

router = APIRouter(prefix="/api/chat", tags=["对话与执行"])
_THREAD_EVENTS_KEEPALIVE_SECONDS = 25


@dataclass(slots=True)
class StreamContext:
    """新对话前置校验通过后打包给 SSE 生成器的上下文。"""

    service: ChatService
    identity: AccessIdentity
    revocations: SessionRevocations
    execution: RunExecution
    thread: ChatThread
    request: ChatStreamRequest | ChatResumeRequest


def get_chat_service(request: Request) -> ChatService:
    """组装无持久数据库会话绑定的 ChatService，避免 SSE 长连接占用业务连接池。"""
    retriever = request.app.state.knowledge_retriever
    return ChatService(
        thread_service=ChatThreadService(session=None),
        execution=request.app.state.execution,
        gate=request.app.state.run_gate,
        knowledge_lookup=retriever.retrieve,
        attempts=request.app.state.run_attempts,
        scoped_embeddings_lookup=retriever.list_scoped_embedding_models,
        thread_events=getattr(request.app.state, "thread_events", None),
    )


async def prepare_stream_context(
    request: ChatStreamRequest,
    http: Request,
    identity: AccessIdentity = Depends(get_stream_identity),
    service: ChatService = Depends(get_chat_service),
) -> AsyncGenerator[StreamContext, None]:
    async with service.prepare_run(identity.user_id, request) as (execution, thread, prepared):
        await enforce_rate_limit("chat", str(identity.user_id), settings.redis.runs_per_minute)
        yield StreamContext(service, identity, http.app.state.session_revocations, execution, thread, prepared)


async def prepare_resume_context(
    request: ChatResumeRequest,
    http: Request,
    identity: AccessIdentity = Depends(get_stream_identity),
    service: ChatService = Depends(get_chat_service),
) -> AsyncGenerator[StreamContext, None]:
    async with service.prepare_run(identity.user_id, request) as (execution, thread, prepared):
        await enforce_rate_limit("chat", str(identity.user_id), settings.redis.runs_per_minute)
        yield StreamContext(service, identity, http.app.state.session_revocations, execution, thread, prepared)


async def _sse_events(ctx: StreamContext) -> AsyncGenerator[ServerSentEvent, None]:
    events = ctx.service.stream_run(ctx.execution, ctx.thread, ctx.request)
    registered_run_id: str | None = None
    async with aclosing(guarded_stream(events, ctx.identity, ctx.revocations)) as stream:
        async for event in stream:
            raw_data = json.dumps(event.data, ensure_ascii=False)
            run_id_hex = str(event.data.get("run_id") or "")
            entry_id: str | None = None
            if run_id_hex:
                if registered_run_id != run_id_hex:
                    registered_run_id = run_id_hex
                    await register_run_meta(
                        run_id_hex,
                        user_id=ctx.identity.user_id,
                        thread_id=ctx.thread.id,
                    )
                entry_id = await append_run_event(run_id_hex, event.event, raw_data)
            yield ServerSentEvent(id=entry_id, event=event.event, raw_data=raw_data)


@router.post("/stream", response_class=EventSourceResponse, summary="发送新消息（SSE 流）")
async def chat_stream(
    ctx: StreamContext = Depends(prepare_stream_context),
) -> AsyncGenerator[ServerSentEvent, None]:
    """新对话流式入口：前置校验通过后进入此生成器，逐条 yield 由 FastAPI 编码为 SSE 帧。"""
    async with aclosing(_sse_events(ctx)) as stream:
        async for event in stream:
            yield event


@router.post("/resume", response_class=EventSourceResponse, summary="提交 HITL 决策恢复执行（SSE 流）")
async def chat_resume(
    ctx: StreamContext = Depends(prepare_resume_context),
) -> AsyncGenerator[ServerSentEvent, None]:
    """HITL 恢复流式入口：注入人工决策并继续逐条 yield 后续 SSE 事件。"""
    async with aclosing(_sse_events(ctx)) as stream:
        async for event in stream:
            yield event


@router.get("/events", response_class=EventSourceResponse, summary="订阅会话异步事件（如回复后合规拦截替换）")
async def chat_thread_events(
    http: Request,
    identity: AccessIdentity = Depends(get_stream_identity),
) -> AsyncGenerator[ServerSentEvent, None]:
    """用户级长连接：接收后台合规审核完成后产出的违规替换卡片事件，无需阻塞对话流结束。"""
    bus: ThreadEventBus = http.app.state.thread_events

    async def source() -> AsyncGenerator[ServerSentEvent, None]:
        with bus.subscribe(identity.user_id) as queue:
            yield ServerSentEvent(event="ready", raw_data="{}")
            while True:
                try:
                    event_name, data = await asyncio.wait_for(
                        queue.get(), timeout=_THREAD_EVENTS_KEEPALIVE_SECONDS,
                    )
                except TimeoutError:
                    yield ServerSentEvent(comment="keepalive")
                    continue
                yield ServerSentEvent(event=event_name, raw_data=json.dumps(data, ensure_ascii=False))

    async with aclosing(guarded_stream(source(), identity, http.app.state.session_revocations)) as stream:
        async for frame in stream:
            yield frame


@router.get("/runs/{run_id}/events", response_class=EventSourceResponse, summary="对话 SSE 断线续传（按 Last-Event-ID 补拉）")
async def resume_run_events(
    run_id: str,
    http: Request,
    last_event_id_header: str | None = Header(default=None, alias="Last-Event-ID"),
    last_event_id_query: str | None = Query(default=None, alias="last_event_id"),
    identity: AccessIdentity = Depends(get_stream_identity),
) -> AsyncGenerator[ServerSentEvent, None]:
    """弱网断线重连后从 Redis Streams 补拉指定 run_id 的未读事件（校验归属权）。"""
    run_id_hex = await verify_run_owner(run_id, identity.user_id)
    if run_id_hex is None:
        raise NotFoundError("对话执行流已过期或无访问权限", code="RUN_STREAM_NOT_FOUND")
    cursor = (last_event_id_header or last_event_id_query or "0-0").strip() or "0-0"
    replay = replay_run_events(run_id_hex, last_event_id=cursor)
    async with aclosing(guarded_stream(replay, identity, http.app.state.session_revocations)) as stream:
        async for entry_id, event_name, raw_data in stream:
            yield ServerSentEvent(id=entry_id, event=event_name, raw_data=raw_data)
