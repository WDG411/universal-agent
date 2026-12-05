# 知识库 HTTP 层区分文件上传、推荐配置和确认入库。列表、预览与事件订阅均受账号权限约束。

from contextlib import aclosing  # 撤销或断开时关闭通知生成器。
from collections.abc import AsyncGenerator  # 引入 AsyncGenerator，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from fastapi import APIRouter, Depends, File, Form, Request, UploadFile  # 按业务模块组织 FastAPI 路由，并让框架注入鉴权、数据库或资源依赖。
from fastapi.sse import EventSourceResponse, ServerSentEvent  # 从异步事件序列创建 SSE 响应，并编码客户端可接收的单条 SSE。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.common.schemas import OkResponse  # 引入 OkResponse，供下文使用。
from app.core.config import settings
from app.infra.analytics import record_metric
from app.infra.database import get_session  # 取得请求级数据库会话。
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.infra.redis import enforce_rate_limit
from app.modules.auth.deps import get_current_user, get_stream_identity  # 引入供本文件共用的 get_current_user、get_stream_user_id。
from app.modules.auth.sessions import AccessIdentity  # 登录会话决定流连接的撤销归属。
from app.modules.auth.streams import guarded_stream  # 统一长连接关闭语义。
from app.modules.auth.models import User  # 引入 User，供下文使用。
from app.modules.knowledge.ingestion.chunking import ChunkingRecommendation  # 引入 ChunkingRecommendation，供下文使用。

from .schemas import (  # 从 .schemas 引入下面这组依赖。
    CreateKnowledgeBaseRequest,  # 补全当前多行表达式的组成项。
    DeleteDocumentRequest,  # 补全当前多行表达式的组成项。
    DeleteKnowledgeBaseRequest,  # 补全当前多行表达式的组成项。
    IngestDocumentRequest,  # 补全当前多行表达式的组成项。
    KnowledgeBaseItem,  # 补全当前多行表达式的组成项。
    KnowledgeDocumentItem,
    KnowledgeSettingsResponse,  # 补全当前多行表达式的组成项。
    RecommendChunkingRequest,  # 补全当前多行表达式的组成项。
    RetrievedChunkItem,  # 补全当前多行表达式的组成项。
    RetrievePreviewRequest,  # 补全当前多行表达式的组成项。
    RetryDocumentRequest,  # 补全当前多行表达式的组成项。
    ToggleDocumentRequest,  # 补全当前多行表达式的组成项。
    UpdateKnowledgeBaseRequest,
    UpdateKnowledgeConfigRequest,
    UpdateKnowledgeSettingsRequest,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from .service import KnowledgeService  # 引入 KnowledgeService，供下文使用。

router = APIRouter(prefix="/api/knowledge", tags=["知识库与 RAG"])  # 创建 APIRouter 实例，结果存入router。


# 声明 get_knowledge_service 入口，具体输入和返回值由签名约束。
def get_knowledge_service(request: Request, session: AsyncSession = Depends(get_session)) -> KnowledgeService:
    return KnowledgeService(session, retriever=request.app.state.knowledge_retriever)  # 返回创建 KnowledgeService 实例。


@router.get("/list", response_model=list[KnowledgeBaseItem], summary="获取知识库及文档列表")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def list_knowledge_bases(  # 声明异步 list_knowledge_bases 入口，具体输入和返回值由签名约束。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> list[KnowledgeBaseItem]:  # 使用list作为当前表达式的输入。
    return await service.list_knowledge_bases(current_user.id)  # 返回等待list_knowledge_bases 的结果。


# 建立用户级订阅后发布就绪事件，后续只发送变更信号。详细进度由列表接口提供。
@router.get("/events", response_class=EventSourceResponse, summary="订阅知识库入库变化")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def knowledge_events(  # 声明异步 knowledge_events 入口，具体输入和返回值由签名约束。
    request: Request,  # 传入当前请求。
    identity: AccessIdentity = Depends(get_stream_identity),  # 验证用户和当前登录会话。
) -> AsyncGenerator[ServerSentEvent, None]:  # 按用户推送文档变化。
    async def notifications() -> AsyncGenerator[ServerSentEvent, None]:  # 订阅数据源由授权流持有。
        with request.app.state.knowledge_notifications.subscribe(identity.user_id) as pending:  # 用户隔离。
            yield ServerSentEvent(event="knowledge_ready", data={})  # 连接成功时让前端查询最新文档。
            while True:  # 等待持久任务事务发出的变更。
                await pending.wait()  # 合并同一时间的多个事件。
                pending.clear()  # 为下一次变化重新等待。
                yield ServerSentEvent(event="knowledge_changed", data={})  # 前端通过列表读取实际进度。

    async with aclosing(guarded_stream(notifications(), identity, request.app.state.session_revocations)) as stream:  # 退出立即移除订阅。
        async for event in stream:  # 只传送仍被授权的消息。
            yield event  # 由 FastAPI 写入 SSE。


@router.post("/create", response_model=KnowledgeBaseItem, summary="新建知识库")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def create_knowledge_base(  # 声明异步 create_knowledge_base 入口，具体输入和返回值由签名约束。
    request: CreateKnowledgeBaseRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> KnowledgeBaseItem:  # 使用KnowledgeBaseItem作为当前表达式的输入。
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


@router.post("/update-config", response_model=KnowledgeBaseItem, summary="更新知识库分块与检索配置")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def update_knowledge_config(  # 声明异步 update_knowledge_config 入口，具体输入和返回值由签名约束。
    request: UpdateKnowledgeConfigRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> KnowledgeBaseItem:  # 使用KnowledgeBaseItem作为当前表达式的输入。
    return await service.update_config(current_user.id, request)  # 返回等待update_config 的结果。


@router.post("/delete", response_model=OkResponse, summary="删除知识库")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def delete_knowledge_base(  # 声明异步 delete_knowledge_base 入口，具体输入和返回值由签名约束。
    request: DeleteKnowledgeBaseRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    return await service.delete_knowledge_base(current_user.id, request)  # 返回等待delete_knowledge_base 的结果。


# 接收 multipart 文件并保存待确认文档，Worker 尚不能领取。
@router.post("/document-upload", response_model=KnowledgeDocumentItem, status_code=201, summary="上传待入库文档")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def upload_document(  # 声明异步 upload_document 入口，具体输入和返回值由签名约束。
    kb_id: UUID = Form(..., description="目标知识库 ID"),  # 传入知识库 ID。
    file: UploadFile = File(..., description="待解析入库的文档文件"),  # 接收参数 file，类型由签名约束。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> KnowledgeDocumentItem:  # 使用KnowledgeDocumentItem作为当前表达式的输入。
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


# 调用只读分块建议的用例，不推进文档状态。
@router.post("/document-recommend-chunking", response_model=ChunkingRecommendation, summary="推荐文档分块策略")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def recommend_chunking(  # 声明异步 recommend_chunking 入口，具体输入和返回值由签名约束。
    request: RecommendChunkingRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> ChunkingRecommendation:  # 使用ChunkingRecommendation作为当前表达式的输入。
    return await service.recommend_document_chunking(current_user.id, request)  # 返回等待recommend_document_chunking 的结果。


# 确认默认或覆盖分块策略后独立提交后台任务。
@router.post("/document-ingest", response_model=KnowledgeDocumentItem, status_code=202, summary="确认文档入库")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def ingest_document(  # 声明异步 ingest_document 入口，具体输入和返回值由签名约束。
    request: IngestDocumentRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> KnowledgeDocumentItem:  # 使用KnowledgeDocumentItem作为当前表达式的输入。
    return await service.ingest_document(current_user.id, request)  # 返回等待ingest_document 的结果。


@router.post("/document-retry", response_model=KnowledgeDocumentItem, status_code=202, summary="重试文档入库")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def retry_document(  # 声明异步 retry_document 入口，具体输入和返回值由签名约束。
    request: RetryDocumentRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> KnowledgeDocumentItem:  # 使用KnowledgeDocumentItem作为当前表达式的输入。
    return await service.retry_document(current_user.id, request)  # 返回等待retry_document 的结果。


@router.post("/document-toggle", response_model=KnowledgeDocumentItem, summary="启用或停用文档检索")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def toggle_document(  # 声明异步 toggle_document 入口，具体输入和返回值由签名约束。
    request: ToggleDocumentRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> KnowledgeDocumentItem:  # 使用KnowledgeDocumentItem作为当前表达式的输入。
    return await service.toggle_document(current_user.id, request)  # 返回等待toggle_document 的结果。


@router.post("/document-delete", response_model=OkResponse, summary="删除知识库文档")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def delete_document(  # 声明异步 delete_document 入口，具体输入和返回值由签名约束。
    request: DeleteDocumentRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    return await service.delete_document(current_user.id, request)  # 返回等待delete_document 的结果。


# 与 Agent 共用检索器，便于在 UI 中验证实际召回结果。
@router.post("/retrieve", response_model=list[RetrievedChunkItem], summary="混合检索与重排预览测试")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def retrieve_preview(  # 声明异步 retrieve_preview 入口，具体输入和返回值由签名约束。
    request: RetrievePreviewRequest,  # 传入当前请求。
    current_user: User = Depends(get_current_user),  # 接收参数 current_user，类型由签名约束。
    service: KnowledgeService = Depends(get_knowledge_service),  # 接收参数 service，类型由签名约束。
) -> list[RetrievedChunkItem]:  # 使用list作为当前表达式的输入。
    return await service.retrieve_preview(current_user.id, request)  # 返回等待retrieve_preview 的结果。


@router.get("/settings", response_model=KnowledgeSettingsResponse, summary="获取当前账号的知识库解析设置")
async def get_knowledge_settings(
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeSettingsResponse:
    return await service.get_settings(current_user.id)


@router.post("/settings", response_model=KnowledgeSettingsResponse, summary="更新当前账号的知识库解析设置")
async def update_knowledge_settings(
    request: UpdateKnowledgeSettingsRequest,
    current_user: User = Depends(get_current_user),
    service: KnowledgeService = Depends(get_knowledge_service),
) -> KnowledgeSettingsResponse:
    return await service.update_settings(current_user.id, request)
