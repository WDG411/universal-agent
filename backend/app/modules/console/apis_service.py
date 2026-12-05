# 控制台受控接口治理子域服务：管理系统级 API 开关（如公开注册开关）与 Redis 缓存。

from collections.abc import Awaitable, Callable
from typing import Any

from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import NotFoundError
from app.core.logging import get_logger
from app.infra.redis import (
    CONSOLE_STATIC_CACHE_TTL_SECONDS,
    cache_delete,
    cache_get_json,
    cache_set_json,
    console_apis_key,
)
from app.modules.auth.models import User

from .models import SystemSetting
from .repository import (
    ConsoleRepository,
    REGISTRATION_ENABLED_KEY,
    get_system_setting,
    upsert_system_setting,
)
from .schemas import ManagedApiItem, ToggleManagedApiRequest

logger = get_logger(__name__)

MANAGED_APIS = (
    {
        "key": REGISTRATION_ENABLED_KEY,
        "method": "POST",
        "path": "/api/auth/register",
        "name": "用户注册接口",
        "description": "关闭后禁止新账号注册与发送注册验证码，登录页自动隐藏创建账号入口，已注册用户不受影响。",
        "default": True,
    },
)

GetSettingFn = Callable[[AsyncSession, str], Awaitable[SystemSetting | None]]
UpsertSettingFn = Callable[..., Awaitable[SystemSetting]]


class ConsoleApisService:
    """封装系统受控接口开关的查询与切换（读走 Redis 缓存，切换开关精准失效）。"""

    def __init__(self, repo: ConsoleRepository) -> None:
        self.repo = repo

    async def list_managed_apis(self, *, getter: GetSettingFn = get_system_setting) -> list[ManagedApiItem]:
        use_cache = getter is get_system_setting
        cache_k = console_apis_key()
        if use_cache:
            cached = await cache_get_json(cache_k)
            if isinstance(cached, list):
                try:
                    return [ManagedApiItem.model_validate(item) for item in cached]
                except Exception:
                    pass

        items: list[ManagedApiItem] = []
        for meta in MANAGED_APIS:
            record = await getter(self.repo.session, meta["key"])
            enabled = bool(record.value) if record is not None else bool(meta["default"])
            items.append(
                ManagedApiItem(
                    key=meta["key"],
                    method=meta["method"],
                    path=meta["path"],
                    name=meta["name"],
                    description=meta["description"],
                    enabled=enabled,
                    updated_at=record.updated_at if record is not None else None,
                )
            )
        if use_cache:
            await cache_set_json(
                cache_k,
                [item.model_dump(mode="json") for item in items],
                ttl_seconds=CONSOLE_STATIC_CACHE_TTL_SECONDS,
            )
        return items

    async def toggle_managed_api(
        self,
        actor: User,
        request: ToggleManagedApiRequest,
        *,
        upserter: UpsertSettingFn = upsert_system_setting,
    ) -> ManagedApiItem:
        meta: dict[str, Any] | None = next((item for item in MANAGED_APIS if item["key"] == request.key), None)
        if meta is None:
            raise NotFoundError("受控接口配置不存在", code="MANAGED_API_NOT_FOUND")
        record = await upserter(
            self.repo.session, request.key, bool(request.enabled), updated_by=actor.id,
        )
        await cache_delete(console_apis_key())
        logger.info("管理员切换系统接口开关", actor_id=actor.id, key=request.key, enabled=request.enabled)
        return ManagedApiItem(
            key=meta["key"],
            method=meta["method"],
            path=meta["path"],
            name=meta["name"],
            description=meta["description"],
            enabled=bool(record.value),
            updated_at=record.updated_at,
        )
