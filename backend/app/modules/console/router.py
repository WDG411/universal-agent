# 系统管理控制台路由：统一校验 console:access 入口权限，并按模块细粒度校验读/写权限。

from fastapi import APIRouter, Depends, Query
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.infra.database import get_session
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.modules.auth.deps import get_current_user, require_permission
from app.modules.auth.models import User

from .analytics import AnalyticsOverviewResponse, ConsoleAnalyticsService
from .schemas import (
    AnnouncementItem,
    ConsoleUserItem,
    CreateAnnouncementRequest,
    CreateMailAccountRequest,
    CreateRoleRequest,
    DeleteAnnouncementRequest,
    DeleteMailAccountRequest,
    DeleteRoleRequest,
    DeleteUserRequest,
    MailAccountItem,
    ManagedApiItem,
    PermissionItem,
    ResetSystemPromptRequest,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    RoleItem,
    SetUserRolesRequest,
    SetUserStatusRequest,
    SystemPromptItem,
    TestMailAccountRequest,
    ToggleAnnouncementRequest,
    ToggleMailAccountRequest,
    ToggleManagedApiRequest,
    UpdateAnnouncementRequest,
    UpdateMailAccountRequest,
    UpdateRoleRequest,
    UpdateSystemPromptRequest,
    UpdateUserRequest,
)
from .service import ConsoleService

router = APIRouter(
    prefix="/api/console",
    tags=["系统控制台"],
    dependencies=[Depends(require_permission("console:access"))],
)


def get_console_service(session: AsyncSession = Depends(get_session)) -> ConsoleService:
    return ConsoleService(session)


def get_analytics_service(session: AsyncSession = Depends(get_session)) -> ConsoleAnalyticsService:
    return ConsoleAnalyticsService(session)


@router.get("/status", response_model=OkResponse, summary="校验管理员控制台访问权限")
async def console_status() -> OkResponse:
    return OkResponse()


# -----------------------------------------------------------------------------
# 数据大屏（PG 长期聚合表 + Redis 实时指标）
# -----------------------------------------------------------------------------


@router.get(
    "/analytics/overview",
    response_model=AnalyticsOverviewResponse,
    dependencies=[Depends(require_permission("console:analytics:read"))],
    summary="获取系统数据大屏总览与日维度趋势",
)
async def get_analytics_overview(
    days: int = Query(default=14, ge=7, le=30, description="统计天数（支持 7 / 14 / 30）"),
    force_refresh: bool = Query(default=False, description="是否绕过短时缓存并同步当日实时快照"),
    service: ConsoleAnalyticsService = Depends(get_analytics_service),
) -> AnalyticsOverviewResponse:
    return await service.get_overview(days=days, force_refresh=force_refresh)


# -----------------------------------------------------------------------------
# 用户管理
# -----------------------------------------------------------------------------


@router.get(
    "/users",
    response_model=list[ConsoleUserItem],
    dependencies=[Depends(require_permission("console:users:read"))],
    summary="获取全站用户清单",
)
async def list_users(
    service: ConsoleService = Depends(get_console_service),
) -> list[ConsoleUserItem]:
    return await service.list_users()


@router.post("/users/update", response_model=ConsoleUserItem, summary="编辑用户资料、邮箱、单一角色、状态与密码")
async def update_user(
    request: UpdateUserRequest,
    actor: User = Depends(require_permission("console:users:write")),
    service: ConsoleService = Depends(get_console_service),
) -> ConsoleUserItem:
    return await service.update_user(actor, request)


@router.post("/users/set-status", response_model=ConsoleUserItem, summary="启用或禁用指定账号")
async def set_user_status(
    request: SetUserStatusRequest,
    actor: User = Depends(require_permission("console:users:write")),
    service: ConsoleService = Depends(get_console_service),
) -> ConsoleUserItem:
    return await service.set_user_status(actor, request)


@router.post("/users/revoke-sessions", response_model=RevokeSessionsResponse, summary="强制注销指定用户全部登录会话")
async def revoke_user_sessions(
    request: RevokeUserSessionsRequest,
    actor: User = Depends(require_permission("console:users:write")),
    service: ConsoleService = Depends(get_console_service),
) -> RevokeSessionsResponse:
    return await service.revoke_user_sessions(actor, request)


@router.post("/users/delete", response_model=OkResponse, summary="永久删除指定用户账号")
async def delete_user(
    request: DeleteUserRequest,
    actor: User = Depends(require_permission("console:users:write")),
    service: ConsoleService = Depends(get_console_service),
) -> OkResponse:
    await service.delete_user(actor, request)
    return OkResponse()


@router.post("/users/set-roles", response_model=ConsoleUserItem, summary="更新指定用户的角色")
async def set_user_roles(
    request: SetUserRolesRequest,
    actor: User = Depends(require_permission("console:users:assign_roles")),
    service: ConsoleService = Depends(get_console_service),
) -> ConsoleUserItem:
    return await service.set_user_roles(actor, request)


# -----------------------------------------------------------------------------
# RBAC 角色与权限管理
# -----------------------------------------------------------------------------


@router.get(
    "/permissions",
    response_model=list[PermissionItem],
    dependencies=[Depends(require_permission("console:roles:read"))],
    summary="获取系统全部权限点清单",
)
async def list_permissions(
    service: ConsoleService = Depends(get_console_service),
) -> list[PermissionItem]:
    return await service.list_permissions()


@router.get(
    "/roles",
    response_model=list[RoleItem],
    dependencies=[Depends(require_permission("console:roles:read"))],
    summary="获取系统角色与权限绑定清单",
)
async def list_roles(
    service: ConsoleService = Depends(get_console_service),
) -> list[RoleItem]:
    return await service.list_roles()


@router.post("/roles/create", response_model=RoleItem, summary="新建自定义角色")
async def create_role(
    request: CreateRoleRequest,
    actor: User = Depends(require_permission("console:roles:write")),
    service: ConsoleService = Depends(get_console_service),
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> RoleItem:
    return await run_idempotent(
        scope="console-role-create",
        actor_id=actor.id,
        key=idempotency_key,
        response_model=RoleItem,
        action=lambda: service.create_role(actor, request),
    )


@router.post("/roles/update", response_model=RoleItem, summary="更新角色信息与权限绑定")
async def update_role(
    request: UpdateRoleRequest,
    actor: User = Depends(require_permission("console:roles:write")),
    service: ConsoleService = Depends(get_console_service),
) -> RoleItem:
    return await service.update_role(actor, request)


@router.post("/roles/delete", response_model=OkResponse, summary="删除自定义角色")
async def delete_role(
    request: DeleteRoleRequest,
    actor: User = Depends(require_permission("console:roles:write")),
    service: ConsoleService = Depends(get_console_service),
) -> OkResponse:
    await service.delete_role(actor, request)
    return OkResponse()


# -----------------------------------------------------------------------------
# 受控接口管理
# -----------------------------------------------------------------------------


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


# -----------------------------------------------------------------------------
# 系统提示词管理
# -----------------------------------------------------------------------------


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


# -----------------------------------------------------------------------------
# 系统公告管理
# -----------------------------------------------------------------------------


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


# -----------------------------------------------------------------------------
# 发信邮箱池管理
# -----------------------------------------------------------------------------


@router.get(
    "/mail-accounts",
    response_model=list[MailAccountItem],
    dependencies=[Depends(require_permission("console:mail:read"))],
    summary="获取发信邮箱池清单",
)
async def list_mail_accounts(
    service: ConsoleService = Depends(get_console_service),
) -> list[MailAccountItem]:
    return await service.list_mail_accounts()


@router.post("/mail-accounts/create", response_model=MailAccountItem, summary="新增发信邮箱")
async def create_mail_account(
    request: CreateMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
    idempotency_key: str | None = Depends(optional_idempotency_key),
) -> MailAccountItem:
    return await run_idempotent(
        scope="console-mail-create",
        actor_id=actor.id,
        key=idempotency_key,
        response_model=MailAccountItem,
        action=lambda: service.create_mail_account(actor, request),
    )


@router.post("/mail-accounts/update", response_model=MailAccountItem, summary="更新发信邮箱配置")
async def update_mail_account(
    request: UpdateMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
) -> MailAccountItem:
    return await service.update_mail_account(actor, request)


@router.post("/mail-accounts/toggle", response_model=MailAccountItem, summary="启用或停用发信邮箱")
async def toggle_mail_account(
    request: ToggleMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
) -> MailAccountItem:
    return await service.toggle_mail_account(actor, request)


@router.post("/mail-accounts/delete", response_model=OkResponse, summary="删除发信邮箱")
async def delete_mail_account(
    request: DeleteMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
) -> OkResponse:
    await service.delete_mail_account(actor, request)
    return OkResponse()


@router.post("/mail-accounts/test", response_model=MailAccountItem, summary="使用指定发信邮箱发送测试邮件")
async def test_mail_account(
    request: TestMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
) -> MailAccountItem:
    return await service.test_mail_account(actor, request)


announcements_router = APIRouter(prefix="/api/announcements", tags=["系统公告"])


@announcements_router.get("/active", response_model=list[AnnouncementItem], summary="获取当前已发布的有效公告")
async def list_active_announcements(
    _user: User = Depends(get_current_user),
    service: ConsoleService = Depends(get_console_service),
) -> list[AnnouncementItem]:
    return await service.list_announcements(published_only=True)
