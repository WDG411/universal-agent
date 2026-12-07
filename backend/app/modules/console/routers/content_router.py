"""控制台受控接口、系统提示词与系统公告子路由。"""

from fastapi import APIRouter, Depends

from app.common.schemas import OkResponse
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.modules.auth.deps import get_current_user, require_permission
from app.modules.auth.models import User

from ..schemas import (
    AnnouncementItem,
    CreateAnnouncementRequest,
    DeleteAnnouncementRequest,
    ManagedApiItem,
    ResetSystemPromptRequest,
    SystemPromptItem,
    ToggleAnnouncementRequest,
    ToggleManagedApiRequest,
    UpdateAnnouncementRequest,
    UpdateSystemPromptRequest,
)
from ..service import ConsoleService
from .deps import get_console_service

router = APIRouter()


@router.get(
    "/apis",
    response_model=list[ManagedApiItem],
    dependencies=[Depends(require_permission("console:apis:read"))],
    summary="获取受控接口开关清单",
)
async def list_managed_apis(
    service: ConsoleService = Depends(get_console_service),
) -> list[ManagedApiItem]:
    return await service.list_managed_apis()


@router.post("/apis/toggle", response_model=ManagedApiItem, summary="切换受控接口开放状态")
async def toggle_managed_api(
    request: ToggleManagedApiRequest,
    actor: User = Depends(require_permission("console:apis:write")),
    service: ConsoleService = Depends(get_console_service),
) -> ManagedApiItem:
    return await service.toggle_managed_api(actor, request)


@router.get(
    "/prompts",
    response_model=list[SystemPromptItem],
    dependencies=[Depends(require_permission("system:settings:write"))],
    summary="获取各模型职责系统提示词与合规规则配置",
)
async def list_prompts(
    service: ConsoleService = Depends(get_console_service),
) -> list[SystemPromptItem]:
    return await service.list_prompts()


@router.post("/prompts/update", response_model=SystemPromptItem, summary="保存自定义系统提示词或合规规则")
async def update_prompt(
    request: UpdateSystemPromptRequest,
    actor: User = Depends(require_permission("system:settings:write")),
    service: ConsoleService = Depends(get_console_service),
) -> SystemPromptItem:
    return await service.update_prompt(actor, request)


@router.post("/prompts/reset", response_model=SystemPromptItem, summary="恢复指定系统提示词为内置默认值")
async def reset_prompt(
    request: ResetSystemPromptRequest,
    actor: User = Depends(require_permission("system:settings:write")),
    service: ConsoleService = Depends(get_console_service),
) -> SystemPromptItem:
    return await service.reset_prompt(actor, request)


@router.get(
    "/announcements",
    response_model=list[AnnouncementItem],
    dependencies=[Depends(require_permission("console:announcements:read"))],
    summary="获取全部系统公告",
)
async def list_announcements(
    service: ConsoleService = Depends(get_console_service),
) -> list[AnnouncementItem]:
    return await service.list_announcements(published_only=False)


@router.post("/announcements/create", response_model=AnnouncementItem, summary="新建系统公告")
async def create_announcement(
    request: CreateAnnouncementRequest,
    actor: User = Depends(require_permission("console:announcements:write")),
    service: ConsoleService = Depends(get_console_service),
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> AnnouncementItem:
    return await run_idempotent(
        scope="console-announcement-create",
        actor_id=actor.id,
        key=idempotency_key,
        response_model=AnnouncementItem,
        action=lambda: service.create_announcement(actor, request),
    )


@router.post("/announcements/update", response_model=AnnouncementItem, summary="更新系统公告")
async def update_announcement(
    request: UpdateAnnouncementRequest,
    actor: User = Depends(require_permission("console:announcements:write")),
    service: ConsoleService = Depends(get_console_service),
) -> AnnouncementItem:
    return await service.update_announcement(actor, request)


@router.post("/announcements/toggle", response_model=AnnouncementItem, summary="切换系统公告上下线状态")
async def toggle_announcement(
    request: ToggleAnnouncementRequest,
    actor: User = Depends(require_permission("console:announcements:write")),
    service: ConsoleService = Depends(get_console_service),
) -> AnnouncementItem:
    return await service.toggle_announcement(actor, request)


@router.post("/announcements/delete", response_model=OkResponse, summary="删除系统公告")
async def delete_announcement(
    request: DeleteAnnouncementRequest,
    actor: User = Depends(require_permission("console:announcements:write")),
    service: ConsoleService = Depends(get_console_service),
) -> OkResponse:
    await service.delete_announcement(actor, request)
    return OkResponse()


announcements_router = APIRouter(prefix="/api/announcements", tags=["系统公告"])


@announcements_router.get("/active", response_model=list[AnnouncementItem], summary="获取当前已发布的有效公告")
async def list_active_announcements(
    _user: User = Depends(get_current_user),
    service: ConsoleService = Depends(get_console_service),
) -> list[AnnouncementItem]:
    return await service.list_announcements(published_only=True)
