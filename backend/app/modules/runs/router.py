# 对话 HTTP 边界。依赖阶段完成鉴权和前置检查，路由只将公开 RunEvent 编码为 SSE，并写入 Redis Stream 支持断线续传。

from collections.abc import AsyncGenerator  # 引入 AsyncGenerator，供下文使用。
from contextlib import aclosing  # 引入 aclosing，供下文使用。
from dataclasses import dataclass  # 引入 dataclass，供下文使用。
import json  # 编解码 JSON 协议与持久化数据。

from fastapi import APIRouter, Depends, Header, Query, Request  # 按业务模块组织 FastAPI 路由，并让框架注入鉴权、数据库或资源依赖。
from fastapi.sse import EventSourceResponse, ServerSentEvent  # 从异步事件序列创建 SSE 响应，并编码客户端可接收的单条 SSE。

from app.core.config import settings  # 读取单账号执行额度。
from app.core.exceptions import NotFoundError
from app.infra.redis import enforce_rate_limit  # 限制昂贵的模型执行请求。
from app.modules.auth.deps import get_stream_identity  # 引入 get_stream_user_id，供下文使用。
from app.modules.auth.sessions import AccessIdentity  # 绑定 SSE 与可撤销会话。
from app.modules.auth.streams import SessionRevocations, guarded_stream  # 关闭已撤销会话的输出。
from app.modules.conversations.models import ChatThread  # 引入 ChatThread，供下文使用。
from app.modules.conversations.service import ChatThreadService  # 引入 ChatThreadService，供下文使用。

from .engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from .schemas import ChatResumeRequest, ChatStreamRequest  # 引入供本文件共用的 ChatResumeRequest、ChatStreamRequest。
from .service import ChatService  # 引入 ChatService，供下文使用。
from .stream_buffer import append_run_event, register_run_meta, replay_run_events, verify_run_owner

router = APIRouter(prefix="/api/chat", tags=["对话与执行"])  # 创建 APIRouter 实例，结果存入router。


@dataclass(slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class StreamContext:  # 定义 StreamContext 的数据结构与行为。
    """新对话前置校验通过后打包给 SSE 生成器的上下文"""

    service: ChatService  # 声明service的类型约束。
    identity: AccessIdentity  # 开流前验证的登录会话。
    revocations: SessionRevocations  # 当前 API 进程的撤销广播。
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
    http: Request,  # 获取应用内的撤销通知实例。
    identity: AccessIdentity = Depends(get_stream_identity),  # 在写入响应前验证会话。
    service: ChatService = Depends(get_chat_service),  # 使用对话应用服务。
) -> AsyncGenerator[StreamContext, None]:  # 把会话执行权留给请求作用域管理。
    async with service.prepare_run(identity.user_id, request) as (execution, thread, prepared):  # 先验证归属与冲突。
        await enforce_rate_limit("chat", str(identity.user_id), settings.redis.runs_per_minute)  # 发起模型前检查共享额度。
        yield StreamContext(service, identity, http.app.state.session_revocations, execution, thread, prepared)  # 绑定本次流的授权。


# 在响应头发送前核对要恢复的中断 ID，避免旧卡片误恢复新的节点。
async def prepare_resume_context(  # 在响应头发送前核对要恢复的中断 ID，避免旧卡片误恢复新的节点。
    request: ChatResumeRequest,  # 传入当前请求。
    http: Request,  # 复用 API 进程通知实例。
    identity: AccessIdentity = Depends(get_stream_identity),  # 验证继续执行者的当前会话。
    service: ChatService = Depends(get_chat_service),  # 获取对话运行服务。
) -> AsyncGenerator[StreamContext, None]:  # 依赖持续持有本轮执行权。
    async with service.prepare_run(identity.user_id, request) as (execution, thread, prepared):  # 确认挂起中断和原轮配置。
        await enforce_rate_limit("chat", str(identity.user_id), settings.redis.runs_per_minute)  # 恢复同样消耗执行额度。
        yield StreamContext(service, identity, http.app.state.session_revocations, execution, thread, prepared)  # 继续受会话撤销保护。


# 唯一的 SSE 编码边界。关闭 HTTP 流时同步关闭服务层迭代器，触发资源回收。
async def _sse_events(ctx: StreamContext) -> AsyncGenerator[ServerSentEvent, None]:  # 唯一的 SSE 编码边界。关闭 HTTP 流时同步关闭服务层迭代器，触发资源回收。
    events = ctx.service.stream_run(ctx.execution, ctx.thread, ctx.request)  # 底层执行由授权流管理。
    registered_run_id: str | None = None
    async with aclosing(guarded_stream(events, ctx.identity, ctx.revocations)) as stream:  # 在受控上下文中aclosing 的结果，退出时自动清理。
        async for event in stream:  # 逐项处理stream中的 event。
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
            yield ServerSentEvent(id=entry_id, event=event.event, raw_data=raw_data)  # 向上游逐条交付产生的数据或事件。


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


@router.get("/runs/{run_id}/events", response_class=EventSourceResponse, summary="对话 SSE 断线续传（按 Last-Event-ID 补拉）")
async def resume_run_events(
    run_id: str,
    http: Request,
    last_event_id_header: str | None = Header(default=None, alias="Last-Event-ID"),
    last_event_id_query: str | None = Query(default=None, alias="last_event_id"),
    identity: AccessIdentity = Depends(get_stream_identity),
) -> AsyncGenerator[ServerSentEvent, None]:
    """弱网断线重连入口：校验 run 归属后，从 Redis Stream 增量回放 Last-Event-ID 之后的事件。"""
    run_id_hex = await verify_run_owner(run_id, identity.user_id)
    if run_id_hex is None:
        raise NotFoundError("找不到对应的对话执行流或无权访问", code="RUN_STREAM_NOT_FOUND")
    cursor = last_event_id_header or last_event_id_query

    async def _replayed() -> AsyncGenerator[ServerSentEvent, None]:
        async for entry_id, event_name, raw_data in replay_run_events(run_id_hex, last_event_id=cursor):
            yield ServerSentEvent(id=entry_id, event=event_name, raw_data=raw_data)

    async with aclosing(guarded_stream(_replayed(), identity, http.app.state.session_revocations)) as stream:
        async for event in stream:
            yield event
