from collections.abc import AsyncGenerator
from uuid import UUID

from fastapi import APIRouter, Depends, File, Form, Request, UploadFile
from fastapi.sse import EventSourceResponse, ServerSentEvent
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.infra.database import get_session
from app.modules.auth.deps import get_current_user, get_stream_user_id
from app.modules.auth.models import User

from .schemas import (
    CreateKnowledgeBaseRequest,
    DeleteDocumentRequest,
    DeleteKnowledgeBaseRequest,
    KnowledgeBaseItem,
    KnowledgeDocumentItem,
    RetrievedChunkItem,
    RetrievePreviewRequest,
    RetryDocumentRequest,
    ToggleDocumentRequest,
    UpdateKnowledgeConfigRequest,
)
from .service import KnowledgeService

router = APIRouter(prefix="/api/knowledge", tags=["知识库与 RAG"])


def get_knowledge_service(session: AsyncSession = Depends(get_session)) -> KnowledgeService:
    return KnowledgeService(session)


@router.get("/list", response_model=list[KnowledgeBaseItem], summary="获取知识库及文档列表")
async def list_knowledge_bases(
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> list[KnowledgeBaseItem]:
    return await service.list_knowledge_bases(current_user.id)


@router.get("/events", response_class=EventSourceResponse, summary="订阅知识库入库变化")
async def knowledge_events(
    request: Request,
    user_id: int = Depends(get_stream_user_id),
) -> AsyncGenerator[ServerSentEvent, None]:
    with request.app.state.knowledge_notifications.subscribe(user_id) as pending:
        yield ServerSentEvent(event="knowledge_ready", data={})
        while True:
            await pending.wait()
            pending.clear()
            yield ServerSentEvent(event="knowledge_changed", data={})


@router.post("/create", response_model=KnowledgeBaseItem, summary="新建知识库")
async def create_knowledge_base(
    request: CreateKnowledgeBaseRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeBaseItem:
    return await service.create_knowledge_base(current_user.id, request)


@router.post("/update-config", response_model=KnowledgeBaseItem, summary="更新知识库分块与检索配置")
async def update_knowledge_config(
    request: UpdateKnowledgeConfigRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeBaseItem:
    return await service.update_config(current_user.id, request)


@router.post("/delete", response_model=OkResponse, summary="删除知识库")
async def delete_knowledge_base(
    request: DeleteKnowledgeBaseRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> OkResponse:
    return await service.delete_knowledge_base(current_user.id, request)


@router.post("/upload", response_model=KnowledgeDocumentItem, status_code=202, summary="上传文档并提交入库")
async def upload_document(
    kb_id: UUID = Form(..., description="目标知识库 ID"),
    file: UploadFile = File(..., description="待解析入库的文档文件"),
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeDocumentItem:
    return await service.upload_document(current_user.id, kb_id, file)


@router.post("/document-retry", response_model=KnowledgeDocumentItem, status_code=202, summary="重试文档入库")
async def retry_document(
    request: RetryDocumentRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeDocumentItem:
    return await service.retry_document(current_user.id, request)


@router.post("/document-toggle", response_model=KnowledgeDocumentItem, summary="启用或停用文档检索")
async def toggle_document(
    request: ToggleDocumentRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeDocumentItem:
    return await service.toggle_document(current_user.id, request)


@router.post("/document-delete", response_model=OkResponse, summary="删除知识库文档")
async def delete_document(
    request: DeleteDocumentRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> OkResponse:
    return await service.delete_document(current_user.id, request)


@router.post("/retrieve", response_model=list[RetrievedChunkItem], summary="混合检索与重排预览测试")
async def retrieve_preview(
    request: RetrievePreviewRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> list[RetrievedChunkItem]:
    return await service.retrieve_preview(current_user.id, request)
