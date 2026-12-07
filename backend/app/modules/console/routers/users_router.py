"""控制台用户管理子路由。"""

from fastapi import APIRouter, Depends

from app.common.schemas import OkResponse
from app.modules.auth.deps import require_permission
from app.modules.auth.models import User

from ..schemas import (
    ConsoleUserItem,
    DeleteUserRequest,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    SetUserRolesRequest,
    SetUserStatusRequest,
    UpdateUserRequest,
)
from ..service import ConsoleService
from .deps import get_console_service

router = APIRouter()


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
