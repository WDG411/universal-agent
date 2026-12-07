"""控制台 RBAC 角色与权限管理子路由。"""

from fastapi import APIRouter, Depends

from app.common.schemas import OkResponse
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.modules.auth.deps import require_permission
from app.modules.auth.models import User

from ..schemas import (
    CreateRoleRequest,
    DeleteRoleRequest,
    PermissionItem,
    RoleItem,
    UpdateRoleRequest,
)
from ..service import ConsoleService
from .deps import get_console_service

router = APIRouter()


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
