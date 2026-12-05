# 组合会话业务用例与运行引擎投影，对外仍沿用 chat-thread 协议。

from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from fastapi import APIRouter, Depends, Query, Request  # 按业务模块组织 FastAPI 路由，并让框架注入鉴权、数据库或资源依赖。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.common.schemas import OkResponse  # 引入 OkResponse，供下文使用。
from app.infra.database import get_session  # 取得请求级数据库会话。
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.modules.auth.deps import get_current_user, get_stream_user_id  # 引入供本文件共用的 get_current_user、get_stream_user_id。
from app.modules.auth.models import User  # 引入 User，供下文使用。
from app.modules.runs.engine.history import CheckpointHistory  # 引入 CheckpointHistory，供下文使用。
from app.modules.runs.read_models import ThreadMessagesResponse, ThreadStateResponse  # 引入供本文件共用的 ThreadMessagesResponse、ThreadStateResponse。

from .schemas import (  # 从 .schemas 引入下面这组依赖。
    ChatThreadItem,  # 补全当前多行表达式的组成项。
    CreateThreadRequest,  # 补全当前多行表达式的组成项。
    DeleteThreadRequest,  # 补全当前多行表达式的组成项。
    PinThreadRequest,
    RenameThreadRequest,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from .service import ChatThreadService  # 引入 ChatThreadService，供下文使用。

router = APIRouter(prefix="/api/chat-thread", tags=["会话管理"])  # 创建 APIRouter 实例，结果存入router。


def get_thread_meta_service(  # 声明 get_thread_meta_service 入口，具体输入和返回值由签名约束。
    session: AsyncSession = Depends(get_session),  # 传入异步数据库会话。
) -> ChatThreadService:  # 使用ChatThreadService作为当前表达式的输入。
    return ChatThreadService(session)  # 返回创建 ChatThreadService 实例。


# 依据兼容入口 ID 解析要读取的检查点适配器。
def get_checkpoint_history(  # 依据兼容入口 ID 解析要读取的检查点适配器。
    request: Request,  # 传入当前请求。
) -> CheckpointHistory:  # 使用CheckpointHistory作为当前表达式的输入。
    # 历史查询和开流使用同一个执行图。请求无需提交任何 Agent 或工作流选择。
    return CheckpointHistory(request.app.state.execution)  # 返回创建 CheckpointHistory 实例。


# 在读图状态或历史前校验会话所有权，避免通过图查询绕过租户过滤。
async def get_owned_thread_id(  # 在读图状态或历史前校验会话所有权，避免通过图查询绕过租户过滤。
    thread_id: UUID = Query(..., description="会话 ID"),  # 传入会话 ID。
    user_id: int = Depends(get_stream_user_id),  # 传入账户 ID。
) -> UUID:  # 使用UUID作为当前表达式的输入。
    await ChatThreadService().require_owned(user_id, thread_id)  # 等待require_owned 的结果完成。
    return thread_id  # 返回会话 ID。


@router.get("/list", response_model=list[ChatThreadItem], summary="获取当前用户会话列表")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def list_threads(  # 声明异步 list_threads 入口，具体输入和返回值由签名约束。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: ChatThreadService = Depends(get_thread_meta_service),  # 接收参数 service，类型由签名约束。
) -> list[ChatThreadItem]:  # 使用list作为当前表达式的输入。
    return await service.list_threads(current_user.id)  # 返回等待list_threads 的结果。


@router.post("/create", response_model=ChatThreadItem, summary="创建新会话")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def create_thread(  # 声明异步 create_thread 入口，具体输入和返回值由签名约束。
    request: CreateThreadRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: ChatThreadService = Depends(get_thread_meta_service),  # 接收参数 service，类型由签名约束。
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> ChatThreadItem:  # 使用ChatThreadItem作为当前表达式的输入。
    return await run_idempotent(
        scope="chat-thread-create",
        actor_id=current_user.id,
        key=idempotency_key,
        response_model=ChatThreadItem,
        action=lambda: service.create_thread(current_user.id, request),
    )


@router.post("/rename", response_model=ChatThreadItem, summary="重命名会话")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def rename_thread(  # 声明异步 rename_thread 入口，具体输入和返回值由签名约束。
    request: RenameThreadRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: ChatThreadService = Depends(get_thread_meta_service),  # 接收参数 service，类型由签名约束。
) -> ChatThreadItem:  # 使用ChatThreadItem作为当前表达式的输入。
    return await service.rename_thread(current_user.id, request)  # 返回等待rename_thread 的结果。


@router.post("/pin", response_model=ChatThreadItem, summary="置顶或取消置顶会话")
async def pin_thread(
    request: PinThreadRequest,
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_meta_service),
) -> ChatThreadItem:
    return await service.pin_thread(current_user.id, request)


# 使用与对话执行共享的会话门闩，在持有执行权时删除元数据和检查点。
@router.post("/delete", response_model=OkResponse, summary="删除会话")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def delete_thread(  # 声明异步 delete_thread 入口，具体输入和返回值由签名约束。
    request: Request,  # 传入当前请求。
    payload: DeleteThreadRequest,  # 传入结构化载荷。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: ChatThreadService = Depends(get_thread_meta_service),  # 接收参数 service，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    await service.delete_thread_with_checkpoints(
        current_user.id,
        payload.thread_id,
        gate=request.app.state.run_gate,
        delete_checkpoints=request.app.state.checkpointer.adelete_thread,
    )
    return OkResponse()  # 返回创建 OkResponse 实例。


# 返回公开历史及未决的人机交互。
@router.get("/messages", response_model=ThreadMessagesResponse, summary="获取会话历史与未决中断")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def get_thread_messages(  # 声明异步 get_thread_messages 入口，具体输入和返回值由签名约束。
    thread_id: UUID = Depends(get_owned_thread_id),  # 传入会话 ID。
    history: CheckpointHistory = Depends(get_checkpoint_history),  # 接收参数 history，类型由签名约束。
) -> ThreadMessagesResponse:  # 使用ThreadMessagesResponse作为当前表达式的输入。
    return await history.get_messages(thread_id)  # 返回等待读取 消息序列。


# 按需返回诊断用的状态与节点信息。
@router.get("/state", response_model=ThreadStateResponse, summary="获取当前 Graph State 快照")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def get_thread_state(  # 声明异步 get_thread_state 入口，具体输入和返回值由签名约束。
    thread_id: UUID = Depends(get_owned_thread_id),  # 传入会话 ID。
    history: CheckpointHistory = Depends(get_checkpoint_history),  # 接收参数 history，类型由签名约束。
) -> ThreadStateResponse:  # 使用ThreadStateResponse作为当前表达式的输入。
    return await history.get_state(thread_id)  # 返回等待读取 图状态。
