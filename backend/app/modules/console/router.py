# 系统管理控制台路由：统一校验 console:access 权限，写操作额外要求 system:settings:write。

from fastapi import APIRouter, Depends
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.infra.database import get_session
from app.modules.auth.deps import require_permission
from app.modules.auth.models import User

from .schemas import (
    ManagedApiItem,
    ToggleManagedApiRequest,
    ConsoleUserItem,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    SetUserStatusRequest,
)
from .service import ConsoleService

router = APIRouter(
    prefix="/api/console",
    tags=["系统控制台"],
    dependencies=[Depends(require_permission("console:access"))],
)


def get_console_service(session: AsyncSession = Depends(get_session)) -> ConsoleService:
    return ConsoleService(session)


@router.get("/status", response_model=OkResponse, summary="校验管理员控制台访问权限")
async def console_status() -> OkResponse:
    return OkResponse()


@router.get("/users", response_model=list[ConsoleUserItem], summary="获取全站用户清单")
async def list_users(
    service: ConsoleService = Depends(get_console_service),
) -> list[ConsoleUserItem]:
    return await service.list_users()


@router.post("/users/set-status", response_model=ConsoleUserItem, summary="启用或禁用指定账号")
async def set_user_status(
    request: SetUserStatusRequest,
    actor: User = Depends(require_permission("system:settings:write")),
    service: ConsoleService = Depends(get_console_service),
) -> ConsoleUserItem:
    return await service.set_user_status(actor, request)


@router.post("/users/revoke-sessions", response_model=RevokeSessionsResponse, summary="强制注销指定用户全部登录会话")
async def revoke_user_sessions(
    request: RevokeUserSessionsRequest,
    actor: User = Depends(require_permission("system:settings:write")),
    service: ConsoleService = Depends(get_console_service),
) -> RevokeSessionsResponse:
    return await service.revoke_user_sessions(actor, request)


@router.get("/apis", response_model=list[ManagedApiItem], summary="获取受控接口开关清单")
async def list_managed_apis(
    service: ConsoleService = Depends(get_console_service),
) -> list[ManagedApiItem]:
    return await service.list_managed_apis()


@router.post("/apis/toggle", response_model=ManagedApiItem, summary="切换受控接口开放状态")
async def toggle_managed_api(
    request: ToggleManagedApiRequest,
    actor: User = Depends(require_permission("system:settings:write")),
    service: ConsoleService = Depends(get_console_service),
) -> ManagedApiItem:
    return await service.toggle_managed_api(actor, request)
