# 对话 HTTP 边界。依赖阶段完成鉴权和前置检查，路由只将公开 RunEvent 编码为 SSE。

from collections.abc import AsyncGenerator  # 引入 AsyncGenerator，供下文使用。
from contextlib import aclosing  # 引入 aclosing，供下文使用。
from dataclasses import dataclass  # 引入 dataclass，供下文使用。
import json  # 编解码 JSON 协议与持久化数据。

from fastapi import APIRouter, Depends, Request  # 按业务模块组织 FastAPI 路由，并让框架注入鉴权、数据库或资源依赖。
from fastapi.sse import EventSourceResponse, ServerSentEvent  # 从异步事件序列创建 SSE 响应，并编码客户端可接收的单条 SSE。

from app.modules.auth.deps import get_stream_user_id  # 引入 get_stream_user_id，供下文使用。
from app.modules.conversations.models import ChatThread  # 引入 ChatThread，供下文使用。
from app.modules.conversations.service import ChatThreadService  # 引入 ChatThreadService，供下文使用。

from .engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from .schemas import ChatResumeRequest, ChatStreamRequest  # 引入供本文件共用的 ChatResumeRequest、ChatStreamRequest。
from .service import ChatService  # 引入 ChatService，供下文使用。

router = APIRouter(prefix="/api/chat", tags=["对话与执行"])  # 创建 APIRouter 实例，结果存入router。


@dataclass(slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class StreamContext:  # 定义 StreamContext 的数据结构与行为。
    """新对话前置校验通过后打包给 SSE 生成器的上下文"""

    service: ChatService  # 声明service的类型约束。
    execution: RunExecution  # 声明execution的类型约束。
    thread: ChatThread  # 声明会话记录的类型约束。
    request: ChatStreamRequest | ChatResumeRequest  # 声明当前请求的类型约束。


# 从应用实例获取图注册表、会话执行权和检索能力。业务服务在短事务中读写数据库。
def get_chat_service(request: Request) -> ChatService:  # 从应用实例获取图注册表、会话执行权和检索能力。业务服务在短事务中读写数据库。
    """组装无持久数据库会话绑定的 ChatService，避免 SSE 长连接占用业务连接池"""
    return ChatService(  # 返回创建 ChatService 实例。
        thread_service=ChatThreadService(session=None),  # 提供异步数据库会话。
        execution=request.app.state.execution,  # 为调用传入 execution。
        gate=request.app.state.run_gate,  # 为调用传入 gate。
        knowledge_lookup=request.app.state.knowledge_retriever.retrieve,  # 提供运行时注入的知识库查询能力。
        attempts=request.app.state.run_attempts,  # 为调用传入 attempts。
    )  # 结束 ChatService 的参数列表。


# 在写入 HTTP 响应头前完成开始新轮次的校验，状态冲突可以直接返回业务错误。
async def prepare_stream_context(  # 在写入 HTTP 响应头前完成开始新轮次的校验，状态冲突可以直接返回业务错误。
    request: ChatStreamRequest,  # 传入当前请求。
    user_id: int = Depends(get_stream_user_id),  # 传入账户 ID。
    service: ChatService = Depends(get_chat_service),  # 接收参数 service，类型由签名约束。
) -> AsyncGenerator[StreamContext, None]:  # 使用固定值明确本项参数。
    """FastAPI 依赖阶段执行前置校验（在发送 HTTP 200 SSE 响应头之前运行）。

    鉴权与会话归属校验均在独立短连接中完成并立即归还连接池，
    确保整个 SSE 生成期间不占用业务数据库连接，同时在出错时返回标准 401/404/409 JSON。
    """
    async with service.prepare_run(user_id, request) as (execution, thread, prepared):  # 在受控上下文中prepare_run 的结果，退出时自动清理。
        yield StreamContext(service=service, execution=execution, thread=thread, request=prepared)  # 向上游逐条交付产生的数据或事件。


# 在响应头发送前核对要恢复的中断 ID，避免旧卡片误恢复新的节点。
async def prepare_resume_context(  # 在响应头发送前核对要恢复的中断 ID，避免旧卡片误恢复新的节点。
    request: ChatResumeRequest,  # 传入当前请求。
    user_id: int = Depends(get_stream_user_id),  # 传入账户 ID。
    service: ChatService = Depends(get_chat_service),  # 接收参数 service，类型由签名约束。
) -> AsyncGenerator[StreamContext, None]:  # 使用固定值明确本项参数。
    """HITL 恢复前置校验依赖（在开启 SSE 响应流前确认挂起中断项与 interrupt_id 匹配）"""
    async with service.prepare_run(user_id, request) as (execution, thread, prepared):  # 在受控上下文中prepare_run 的结果，退出时自动清理。
        yield StreamContext(service=service, execution=execution, thread=thread, request=prepared)  # 向上游逐条交付产生的数据或事件。


# 唯一的 SSE 编码边界。关闭 HTTP 流时同步关闭服务层迭代器，触发资源回收。
async def _sse_events(ctx: StreamContext) -> AsyncGenerator[ServerSentEvent, None]:  # 唯一的 SSE 编码边界。关闭 HTTP 流时同步关闭服务层迭代器，触发资源回收。
    async with aclosing(ctx.service.stream_run(ctx.execution, ctx.thread, ctx.request)) as stream:  # 在受控上下文中aclosing 的结果，退出时自动清理。
        async for event in stream:  # 逐项处理stream中的 event。
            yield ServerSentEvent(event=event.event, raw_data=json.dumps(event.data, ensure_ascii=False))  # 向上游逐条交付产生的数据或事件。


# 新消息入口，SSE 的执行标识与这次请求对应。
@router.post("/stream", response_class=EventSourceResponse, summary="发送新消息（SSE 流）")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def chat_stream(  # 声明异步 chat_stream 入口，具体输入和返回值由签名约束。
    ctx: StreamContext = Depends(prepare_stream_context),  # 接收参数 ctx，类型由签名约束。
) -> AsyncGenerator[ServerSentEvent, None]:  # 使用固定值明确本项参数。
    """新对话流式入口：前置校验通过后进入此生成器，逐条 yield 由 FastAPI 编码为 SSE 帧"""
    async with aclosing(_sse_events(ctx)) as stream:  # 在受控上下文中aclosing 的结果，退出时自动清理。
        async for event in stream:  # 逐项处理stream中的 event。
            yield event  # 向上游逐条交付产生的数据或事件。


# 提交人工决策后的继续执行入口，沿用原轮次配置。
@router.post("/resume", response_class=EventSourceResponse, summary="提交 HITL 决策恢复执行（SSE 流）")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def chat_resume(  # 声明异步 chat_resume 入口，具体输入和返回值由签名约束。
    ctx: StreamContext = Depends(prepare_resume_context),  # 接收参数 ctx，类型由签名约束。
) -> AsyncGenerator[ServerSentEvent, None]:  # 使用固定值明确本项参数。
    """HITL 恢复流式入口：注入人工决策并继续逐条 yield 后续 SSE 事件"""
    async with aclosing(_sse_events(ctx)) as stream:  # 在受控上下文中aclosing 的结果，退出时自动清理。
        async for event in stream:  # 逐项处理stream中的 event。
            yield event  # 向上游逐条交付产生的数据或事件。
