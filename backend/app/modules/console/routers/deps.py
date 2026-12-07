"""控制台路由共享依赖与子路由聚合。"""

from fastapi import Depends
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.database import get_session

from ..analytics import ConsoleAnalyticsService
from ..service import ConsoleService


def get_console_service(session: AsyncSession = Depends(get_session)) -> ConsoleService:
    return ConsoleService(session)


def get_analytics_service(session: AsyncSession = Depends(get_session)) -> ConsoleAnalyticsService:
    return ConsoleAnalyticsService(session)
