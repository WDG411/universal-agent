from uuid import UUID

from fastapi import APIRouter, Depends, Query, Request
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.exceptions import NotFoundError
from app.infra.database import get_session
from app.modules.auth.deps import get_current_user
from app.modules.auth.models import User

from .schemas import (
    ChatThreadItem,
    CreateThreadRequest,
    DeleteThreadRequest,
    RenameThreadRequest,
    ThreadMessagesResponse,
    ThreadStateResponse,
)
from .service import ChatThreadService

router = APIRouter(prefix="/api/chat-thread", tags=["会话管理"])


def get_thread_meta_service(
    request: Request,
    session: AsyncSession = Depends(get_session),
) -> ChatThreadService:
    """组装仅操作会话元数据与 Checkpointer 清理的 Service"""
    checkpointer = getattr(request.app.state, "checkpointer", None)
    active_threads = getattr(request.app.state, "active_threads", None)
    return ChatThreadService(
        session=session,
        checkpointer=checkpointer,
        active_threads=active_threads,
    )


def get_thread_graph_service(
    request: Request,
    agent_id: str = Query(..., min_length=1, description="显式指定的目标 Agent ID"),
    session: AsyncSession = Depends(get_session),
) -> ChatThreadService:
    """组装带状态图读取能力的 Service（要求前端显式传入 agent_id）"""
    spec = request.app.state.agent_registry.get(agent_id)
    if spec is None:
        raise NotFoundError(f"Agent '{agent_id}' 不存在", code="AGENT_NOT_FOUND")
    checkpointer = getattr(request.app.state, "checkpointer", None)
    return ChatThreadService(session=session, graph=spec.graph, checkpointer=checkpointer)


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


@router.post("/delete", response_model=OkResponse, summary="删除会话")
async def delete_thread(
    request: DeleteThreadRequest,
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_meta_service),
) -> OkResponse:
    await service.delete_thread(current_user.id, request)
    return OkResponse()


@router.get("/messages", response_model=ThreadMessagesResponse, summary="获取会话历史与未决中断")
async def get_thread_messages(
    thread_id: UUID = Query(..., description="会话 ID"),
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_graph_service),
) -> ThreadMessagesResponse:
    return await service.get_messages(current_user.id, thread_id)


@router.get("/state", response_model=ThreadStateResponse, summary="获取当前 Graph State 快照")
async def get_thread_state(
    thread_id: UUID = Query(..., description="会话 ID"),
    current_user: User = Depends(get_current_user),
    service: ChatThreadService = Depends(get_thread_graph_service),
) -> ThreadStateResponse:
    return await service.get_state(current_user.id, thread_id)
