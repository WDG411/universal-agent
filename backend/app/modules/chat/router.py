from collections.abc import AsyncGenerator
from contextlib import aclosing
from dataclasses import dataclass

from fastapi import APIRouter, Depends, Request
from fastapi.sse import EventSourceResponse, ServerSentEvent
from langgraph.graph.state import CompiledStateGraph

from app.modules.auth.deps import get_stream_user_id
from app.modules.chat_thread.models import ChatThread
from app.modules.chat_thread.service import ChatThreadService

from .schemas import ChatResumeRequest, ChatStreamRequest
from .service import ChatService

router = APIRouter(prefix="/api/chat", tags=["对话与执行"])


@dataclass(slots=True)
class StreamContext:
    """新对话前置校验通过后打包给 SSE 生成器的上下文"""

    service: ChatService
    graph: CompiledStateGraph
    thread: ChatThread
    request: ChatStreamRequest | ChatResumeRequest


def get_chat_service(request: Request) -> ChatService:
    """组装无持久数据库会话绑定的 ChatService，避免 SSE 长连接占用业务连接池"""
    return ChatService(
        thread_service=ChatThreadService(session=None),
        registry=request.app.state.agent_registry,
        active_threads=request.app.state.active_threads,
    )


async def prepare_stream_context(
    request: ChatStreamRequest,
    user_id: int = Depends(get_stream_user_id),
    service: ChatService = Depends(get_chat_service),
) -> AsyncGenerator[StreamContext, None]:
    """FastAPI 依赖阶段执行前置校验（在发送 HTTP 200 SSE 响应头之前运行）。

    鉴权与会话归属校验均在独立短连接中完成并立即归还连接池，
    确保整个 SSE 生成期间不占用业务数据库连接，同时在出错时返回标准 401/404/409 JSON。
    """
    async with service.prepare_run(user_id, request) as (graph, thread, request):
        yield StreamContext(service=service, graph=graph, thread=thread, request=request)


async def prepare_resume_context(
    request: ChatResumeRequest,
    user_id: int = Depends(get_stream_user_id),
    service: ChatService = Depends(get_chat_service),
) -> AsyncGenerator[StreamContext, None]:
    """HITL 恢复前置校验依赖（在开启 SSE 响应流前确认挂起中断项与 interrupt_id 匹配）"""
    async with service.prepare_run(user_id, request) as (graph, thread, request):
        yield StreamContext(service=service, graph=graph, thread=thread, request=request)


@router.post("/stream", response_class=EventSourceResponse, summary="发送新消息（SSE 流）")
async def chat_stream(
    ctx: StreamContext = Depends(prepare_stream_context),
) -> AsyncGenerator[ServerSentEvent, None]:
    """新对话流式入口：前置校验通过后进入此生成器，逐条 yield 由 FastAPI 编码为 SSE 帧"""
    async with aclosing(ctx.service.stream_run(ctx.graph, ctx.thread, ctx.request)) as stream:
        async for sse in stream:
            yield sse


@router.post("/resume", response_class=EventSourceResponse, summary="提交 HITL 决策恢复执行（SSE 流）")
async def chat_resume(
    ctx: StreamContext = Depends(prepare_resume_context),
) -> AsyncGenerator[ServerSentEvent, None]:
    """HITL 恢复流式入口：注入人工决策并继续逐条 yield 后续 SSE 事件"""
    async with aclosing(ctx.service.stream_run(ctx.graph, ctx.thread, ctx.request)) as stream:
        async for sse in stream:
            yield sse
