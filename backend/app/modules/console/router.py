# 系统管理控制台路由聚合入口：统一校验 console:access 入口权限，按子域挂载各独立路由模块。

from fastapi import APIRouter, Depends, Query

from app.common.schemas import OkResponse
from app.modules.auth.deps import require_permission

from .analytics import AnalyticsOverviewResponse, ConsoleAnalyticsService
from .routers import (
    announcements_router,
    content_router,
    get_analytics_service,
    get_console_service,
    mail_router,
    roles_router,
    users_router,
)

__all__ = [
    "announcements_router",
    "get_analytics_service",
    "get_console_service",
    "router",
]

router = APIRouter(
    prefix="/api/console",
    tags=["系统控制台"],
    dependencies=[Depends(require_permission("console:access"))],
)


@router.get("/status", response_model=OkResponse, summary="校验管理员控制台访问权限")
async def console_status() -> OkResponse:
    return OkResponse()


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


router.include_router(users_router)
router.include_router(roles_router)
router.include_router(content_router)
router.include_router(mail_router)
