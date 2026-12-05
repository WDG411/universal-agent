# 系统级键值开关读取（带 Redis 热点缓存），供 auth 与 console 共用，消除 auth -> console 循环依赖。

from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.redis import (
    SYSTEM_SETTING_CACHE_TTL_SECONDS,
    cache_get_json,
    cache_set_json,
    system_setting_key,
)
from app.infra.system_models import SystemSetting

REGISTRATION_ENABLED_KEY = "registration_enabled"


async def is_registration_enabled(session: AsyncSession) -> bool:
    """查询系统注册接口开关（带 Redis 缓存）；未配置时默认开放。"""
    cache_k = system_setting_key(REGISTRATION_ENABLED_KEY)
    cached = await cache_get_json(cache_k)
    if isinstance(cached, dict) and "value" in cached:
        return bool(cached["value"])

    record = await session.get(SystemSetting, REGISTRATION_ENABLED_KEY)
    enabled = True if record is None else bool(record.value)
    await cache_set_json(cache_k, {"value": enabled}, ttl_seconds=SYSTEM_SETTING_CACHE_TTL_SECONDS)
    return enabled
