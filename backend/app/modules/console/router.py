# 系统管理控制台路由：统一校验 console:access 权限，供管理员后续接入服务治理开关。

from fastapi import APIRouter, Depends

from app.common.schemas import OkResponse
from app.modules.auth.deps import require_permission

router = APIRouter(
    prefix="/api/console",
    tags=["系统控制台"],
    dependencies=[Depends(require_permission("console:access"))],
)


@router.get("/status", response_model=OkResponse, summary="校验管理员控制台访问权限")
async def console_status() -> OkResponse:
    return OkResponse()
