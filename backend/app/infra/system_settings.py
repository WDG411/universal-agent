# 系统级键值开关与提示词配置读取（带 Redis 热点缓存），供 auth、runs 与 console 共用，保持单向依赖。

from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.database import open_session
from app.infra.redis import (
    SYSTEM_SETTING_CACHE_TTL_SECONDS,
    cache_get_json,
    cache_set_json,
    system_setting_key,
)
from app.infra.system_models import SystemSetting

REGISTRATION_ENABLED_KEY = "registration_enabled"
SYSTEM_PROMPTS_KEY = "system_prompts"


def _normalize_prompt_overrides(raw: object) -> dict[str, str]:
    if not isinstance(raw, dict):
        return {}
    return {
        key: value
        for key, value in raw.items()
        if isinstance(key, str) and isinstance(value, str)
    }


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


async def get_system_prompt_overrides(session: AsyncSession | None = None) -> dict[str, str]:
    """查询控制台自定义的系统提示词覆盖映射（优先命中 Redis，未命中时回源 PostgreSQL）。"""
    cache_k = system_setting_key(SYSTEM_PROMPTS_KEY)
    cached = await cache_get_json(cache_k)
    if isinstance(cached, dict) and "value" in cached:
        return _normalize_prompt_overrides(cached["value"])

    if session is not None:
        record = await session.get(SystemSetting, SYSTEM_PROMPTS_KEY)
    else:
        async with open_session() as db:
            record = await db.get(SystemSetting, SYSTEM_PROMPTS_KEY)

    overrides = _normalize_prompt_overrides(record.value if record is not None else None)
    await cache_set_json(cache_k, {"value": overrides}, ttl_seconds=SYSTEM_SETTING_CACHE_TTL_SECONDS)
    return overrides
