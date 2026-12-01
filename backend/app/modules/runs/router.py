# 对话 HTTP 边界。依赖阶段完成鉴权和前置检查，路由只将公开 RunEvent 编码为 SSE。

from collections.abc import AsyncGenerator
from contextlib import aclosing
from dataclasses import dataclass
import json

from fastapi import APIRouter, Depends, Request
from fastapi.sse import EventSourceResponse, ServerSentEvent

from app.modules.auth.deps import get_stream_user_id
from app.modules.conversations.models import ChatThread
from app.modules.conversations.service import ChatThreadService

from .engine.execution import RunExecution
from .schemas import ChatResumeRequest, ChatStreamRequest
from .service import ChatService

router = APIRouter(prefix="/api/chat", tags=["对话与执行"])


@dataclass(slots=True)
class StreamContext:
    """新对话前置校验通过后打包给 SSE 生成器的上下文"""

    service: ChatService
    execution: RunExecution
    thread: ChatThread
    request: ChatStreamRequest | ChatResumeRequest


# 从应用实例获取图注册表、会话执行权和检索能力。业务服务在短事务中读写数据库。
def get_chat_service(request: Request) -> ChatService:
    """组装无持久数据库会话绑定的 ChatService，避免 SSE 长连接占用业务连接池"""
    return ChatService(
        thread_service=ChatThreadService(session=None),
        registry=request.app.state.agent_registry,
        gate=request.app.state.run_gate,
        knowledge_lookup=request.app.state.knowledge_retriever.retrieve,
        attempts=request.app.state.run_attempts,
    )


# 在写入 HTTP 响应头前完成开始新轮次的校验，状态冲突可以直接返回业务错误。
async def prepare_stream_context(
    request: ChatStreamRequest,
    user_id: int = Depends(get_stream_user_id),
    service: ChatService = Depends(get_chat_service),
) -> AsyncGenerator[StreamContext, None]:
    """FastAPI 依赖阶段执行前置校验（在发送 HTTP 200 SSE 响应头之前运行）。

    鉴权与会话归属校验均在独立短连接中完成并立即归还连接池，
    确保整个 SSE 生成期间不占用业务数据库连接，同时在出错时返回标准 401/404/409 JSON。
    """
    async with service.prepare_run(user_id, request) as (execution, thread, prepared):
        yield StreamContext(service=service, execution=execution, thread=thread, request=prepared)


# 在响应头发送前核对要恢复的中断 ID，避免旧卡片误恢复新的节点。
async def prepare_resume_context(
    request: ChatResumeRequest,
    user_id: int = Depends(get_stream_user_id),
    service: ChatService = Depends(get_chat_service),
) -> AsyncGenerator[StreamContext, None]:
    """HITL 恢复前置校验依赖（在开启 SSE 响应流前确认挂起中断项与 interrupt_id 匹配）"""
    async with service.prepare_run(user_id, request) as (execution, thread, prepared):
        yield StreamContext(service=service, execution=execution, thread=thread, request=prepared)


# 唯一的 SSE 编码边界。关闭 HTTP 流时同步关闭服务层迭代器，触发资源回收。
async def _sse_events(ctx: StreamContext) -> AsyncGenerator[ServerSentEvent, None]:
    async with aclosing(ctx.service.stream_run(ctx.execution, ctx.thread, ctx.request)) as stream:
        async for event in stream:
            yield ServerSentEvent(event=event.event, raw_data=json.dumps(event.data, ensure_ascii=False))


# 新消息入口，SSE 的执行标识与这次请求对应。
@router.post("/stream", response_class=EventSourceResponse, summary="发送新消息（SSE 流）")
async def chat_stream(
    ctx: StreamContext = Depends(prepare_stream_context),
) -> AsyncGenerator[ServerSentEvent, None]:
    """新对话流式入口：前置校验通过后进入此生成器，逐条 yield 由 FastAPI 编码为 SSE 帧"""
    async with aclosing(_sse_events(ctx)) as stream:
        async for event in stream:
            yield event


# 提交人工决策后的继续执行入口，沿用原轮次配置。
@router.post("/resume", response_class=EventSourceResponse, summary="提交 HITL 决策恢复执行（SSE 流）")
async def chat_resume(
    ctx: StreamContext = Depends(prepare_resume_context),
) -> AsyncGenerator[ServerSentEvent, None]:
    """HITL 恢复流式入口：注入人工决策并继续逐条 yield 后续 SSE 事件"""
    async with aclosing(_sse_events(ctx)) as stream:
        async for event in stream:
            yield event
