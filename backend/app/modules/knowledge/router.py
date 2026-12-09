import asyncio
# 知识库 HTTP 层区分文件上传、推荐配置和确认入库。列表、预览与事件订阅均受账号权限约束。

from collections.abc import AsyncGenerator
from contextlib import aclosing
from uuid import UUID

from fastapi import APIRouter, Depends, File, Form, Header, Request, UploadFile
from fastapi.sse import EventSourceResponse, ServerSentEvent
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.config import settings
from app.core.crypto import CLIENT_PUBKEY_HEADER, seal_secret_for_client
from app.infra.analytics import record_metric
from app.infra.database import get_session
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.infra.redis import enforce_rate_limit
from app.modules.auth.deps import get_current_user, get_stream_identity
from app.modules.auth.models import User
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import guarded_stream
from app.modules.knowledge.ingestion.chunking import ChunkingRecommendation

from .schemas import (
    CreateKnowledgeBaseRequest,
    DeleteDocumentRequest,
    DeleteKnowledgeBaseRequest,
    IngestDocumentRequest,
    KnowledgeBaseItem,
    KnowledgeDocumentItem,
    KnowledgeSettingsResponse,
    RecommendChunkingRequest,
    RetrievedChunkItem,
    RetrievePreviewRequest,
    RetryDocumentRequest,
    ToggleDocumentRequest,
    UpdateKnowledgeBaseRequest,
    UpdateKnowledgeConfigRequest,
    UpdateKnowledgeSettingsRequest,
)
from .service import KnowledgeService

router = APIRouter(prefix="/api/knowledge", tags=["知识库与 RAG"])


def get_knowledge_service(request: Request, session: AsyncSession = Depends(get_session)) -> KnowledgeService:
    return KnowledgeService(session, retriever=request.app.state.knowledge_retriever)


def _seal_knowledge_settings(
    response: KnowledgeSettingsResponse,
    client_pubkey: str | None,
) -> KnowledgeSettingsResponse:
    if not client_pubkey or response.mineru_token is None:
        return response
    return response.model_copy(
        update={"mineru_token": seal_secret_for_client(response.mineru_token, client_pubkey)},
    )


@router.get("/list", response_model=list[KnowledgeBaseItem], summary="获取知识库及文档列表")
async def list_knowledge_bases(
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> list[KnowledgeBaseItem]:
    return await service.list_knowledge_bases(current_user.id)


@router.get("/events", response_class=EventSourceResponse, summary="订阅知识库入库变化")
async def knowledge_events(
    request: Request,
    identity: AccessIdentity = Depends(get_stream_identity),
) -> AsyncGenerator[ServerSentEvent, None]:
    async def notifications() -> AsyncGenerator[ServerSentEvent, None]:
        with request.app.state.knowledge_notifications.subscribe(identity.user_id) as pending:
            yield ServerSentEvent(event="knowledge_ready", data={})
            while True:
                try:
                    await asyncio.wait_for(pending.wait(), timeout=25.0)
                except TimeoutError:
                    yield ServerSentEvent(comment="keepalive")
                    continue
                pending.clear()
                yield ServerSentEvent(event="knowledge_changed", data={})

    async with aclosing(guarded_stream(notifications(), identity, request.app.state.session_revocations)) as stream:
        async for event in stream:
            yield event


@router.post("/create", response_model=KnowledgeBaseItem, summary="新建知识库")
async def create_knowledge_base(
    request: CreateKnowledgeBaseRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> KnowledgeBaseItem:
    return await run_idempotent(
        scope="knowledge-create",
        actor_id=current_user.id,
        key=idempotency_key,
        response_model=KnowledgeBaseItem,
        action=lambda: service.create_knowledge_base(current_user.id, request),
    )


@router.post("/update", response_model=KnowledgeBaseItem, summary="更新知识库名称与描述")
async def update_knowledge_base(
    request: UpdateKnowledgeBaseRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeBaseItem:
    return await service.update_knowledge_base(current_user.id, request)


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


@router.post("/document-upload", response_model=KnowledgeDocumentItem, status_code=201, summary="上传待入库文档")
async def upload_document(
    kb_id: UUID = Form(..., description="目标知识库 ID"),
    file: UploadFile = File(..., description="待解析入库的文档文件"),
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> KnowledgeDocumentItem:
    await enforce_rate_limit("knowledge-upload", str(current_user.id), settings.redis.uploads_per_minute)

    async def _do_upload() -> KnowledgeDocumentItem:
        item = await service.upload_document(current_user.id, kb_id, file)
        await record_metric("documents_uploaded")
        return item

    return await run_idempotent(
        scope="knowledge-upload",
        actor_id=current_user.id,
        key=idempotency_key,
        response_model=KnowledgeDocumentItem,
        action=_do_upload,
    )


@router.post("/document-recommend-chunking", response_model=ChunkingRecommendation, summary="推荐文档分块策略")
async def recommend_chunking(
    request: RecommendChunkingRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> ChunkingRecommendation:
    return await service.recommend_document_chunking(current_user.id, request)


@router.post("/document-ingest", response_model=KnowledgeDocumentItem, status_code=202, summary="确认文档入库")
async def ingest_document(
    request: IngestDocumentRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeDocumentItem:
    return await service.ingest_document(current_user.id, request)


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


@router.get("/settings", response_model=KnowledgeSettingsResponse, summary="获取当前账号的知识库解析设置")
async def get_knowledge_settings(
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> KnowledgeSettingsResponse:
    return _seal_knowledge_settings(await service.get_settings(current_user.id), client_pubkey)


@router.post("/settings", response_model=KnowledgeSettingsResponse, summary="更新当前账号的知识库解析设置")
async def update_knowledge_settings(
    request: UpdateKnowledgeSettingsRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> KnowledgeSettingsResponse:
    return _seal_knowledge_settings(await service.update_settings(current_user.id, request), client_pubkey)
