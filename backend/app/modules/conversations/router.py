# 组合会话业务用例与运行引擎投影，对外仍沿用 chat-thread 协议。

from uuid import UUID

from fastapi import APIRouter, Depends, Query, Request
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.infra.database import get_session
from app.modules.auth.deps import get_current_user, get_stream_user_id
from app.modules.auth.models import User
from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.history import CheckpointHistory
from app.modules.runs.read_models import ThreadMessagesResponse, ThreadStateResponse

from .schemas import (
    ChatThreadItem,
    CreateThreadRequest,
    DeleteThreadRequest,
    RenameThreadRequest,
)
from .service import ChatThreadService

router = APIRouter(prefix="/api/chat-thread", tags=["会话管理"])


def get_thread_meta_service(
    session: AsyncSession = Depends(get_session),
) -> ChatThreadService:
    return ChatThreadService(session)


# 依据兼容入口 ID 解析要读取的检查点适配器。
def get_checkpoint_history(
    request: Request,
    agent_id: str = Query(..., min_length=1, description="显式指定的目标 Agent ID"),
) -> CheckpointHistory:
    return CheckpointHistory(RunExecution.select(request.app.state.agent_registry, agent_id))


# 在读图状态或历史前校验会话所有权，避免通过图查询绕过租户过滤。
async def get_owned_thread_id(
    thread_id: UUID = Query(..., description="会话 ID"),
    user_id: int = Depends(get_stream_user_id),
) -> UUID:
    await ChatThreadService().require_owned(user_id, thread_id)
    return thread_id


@router.get("/list", response_model=list[ChatThreadItem], summary="获取当前用户会话列表")
async def list_threads(
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_meta_service),
) -> list[ChatThreadItem]:
    return await service.list_threads(current_user.id)


@router.post("/create", response_model=ChatThreadItem, summary="创建新会话")
async def create_thread(
    request: CreateThreadRequest,
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_meta_service),
) -> ChatThreadItem:
    return await service.create_thread(current_user.id, request)


@router.post("/rename", response_model=ChatThreadItem, summary="重命名会话")
async def rename_thread(
    request: RenameThreadRequest,
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_meta_service),
) -> ChatThreadItem:
    return await service.rename_thread(current_user.id, request)


# 使用与对话执行共享的会话门闩，在持有执行权时删除元数据和检查点。
@router.post("/delete", response_model=OkResponse, summary="删除会话")
async def delete_thread(
    request: Request,
    payload: DeleteThreadRequest,
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_meta_service),
) -> OkResponse:
    thread = await service.require_owned(current_user.id, payload.thread_id)
    with request.app.state.run_gate.reserve(thread.id):
        await service.delete_thread(thread)
        await request.app.state.checkpointer.adelete_thread(str(thread.id))
    return OkResponse()


# 返回公开历史及未决的人机交互。
@router.get("/messages", response_model=ThreadMessagesResponse, summary="获取会话历史与未决中断")
async def get_thread_messages(
    thread_id: UUID = Depends(get_owned_thread_id),
    history: CheckpointHistory = Depends(get_checkpoint_history),
) -> ThreadMessagesResponse:
    return await history.get_messages(thread_id)


# 按需返回诊断用的状态与节点信息。
@router.get("/state", response_model=ThreadStateResponse, summary="获取当前 Graph State 快照")
async def get_thread_state(
    thread_id: UUID = Depends(get_owned_thread_id),
    history: CheckpointHistory = Depends(get_checkpoint_history),
) -> ThreadStateResponse:
    return await history.get_state(thread_id)
