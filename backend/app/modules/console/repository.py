# 系统控制台数据访问门面：组合用户、RBAC 角色权限与公告/邮箱池子仓储，对外提供稳定入口。

from datetime import datetime, timezone

from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.redis import cache_delete, system_setting_key
from app.infra.system_models import SystemSetting
from app.infra.system_settings import REGISTRATION_ENABLED_KEY, is_registration_enabled

from .content_repository import ConsoleContentRepository
from .roles_repository import ConsoleRolesRepository
from .users_repository import ConsoleUsersRepository, pick_primary_role


class ConsoleRepository(
    ConsoleUsersRepository,
    ConsoleRolesRepository,
    ConsoleContentRepository,
):
    """控制台组合仓储门面：按子域拆分实现，保持上层服务调用面零破坏。"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session


async def get_system_setting(session: AsyncSession, key: str) -> SystemSetting | None:
    return await session.get(SystemSetting, key)


async def upsert_system_setting(session: AsyncSession, key: str, value: object, *, updated_by: int) -> SystemSetting:
    now = datetime.now(timezone.utc)
    record = await session.get(SystemSetting, key)
    if record is None:
        record = SystemSetting(key=key, value=value, updated_at=now, updated_by=updated_by)
        session.add(record)
    else:
        record.value = value
        record.updated_at = now
        record.updated_by = updated_by
    await session.commit()
    await session.refresh(record)
    await cache_delete(system_setting_key(key))
    return record


__all__ = [
    "ConsoleRepository",
    "REGISTRATION_ENABLED_KEY",
    "get_system_setting",
    "is_registration_enabled",
    "pick_primary_role",
    "upsert_system_setting",
]
