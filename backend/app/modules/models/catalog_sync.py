# 模型目录运行时同步器：从 PostgreSQL 构建进程内 ModelRegistry 快照，并通过 LISTEN/NOTIFY 跨进程刷新。

import asyncio
from collections.abc import Mapping
from dataclasses import asdict, replace
from typing import Any
from weakref import WeakValueDictionary

from psycopg import AsyncConnection

from app.core.config import load_merged_env, settings
from app.core.crypto import decrypt_key
from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.llm import ModelRegistry, ProviderSpec, model_registry
from app.infra.llm.providers import PROVIDERS
from app.infra.llm.roles import ROLE_SPECS

from .models import ModelEntry, ModelPlatform, RoleBinding
from .repository import CHANGE_CHANNEL, ModelCatalogRepository

logger = get_logger(__name__)
_KIND_SECTION = {"chat": "models", "embedding": "embeddings", "rerank": "rerankers"}
_refresh_locks: WeakValueDictionary[int, asyncio.Lock] = WeakValueDictionary()
_listener_healthy: bool = False


def set_catalog_listener_healthy(healthy: bool) -> None:
    """更新 PostgreSQL LISTEN/NOTIFY 监听器健康标记。"""
    global _listener_healthy
    _listener_healthy = healthy


def is_catalog_listener_healthy() -> bool:
    """返回 PostgreSQL LISTEN/NOTIFY 监听器当前是否健康在线。"""
    return _listener_healthy


def _get_refresh_lock(user_id: int) -> asyncio.Lock:
    lock = _refresh_locks.get(user_id)
    if lock is None:
        lock = asyncio.Lock()
        _refresh_locks[user_id] = lock
    return lock


def default_base_url(provider: str, env: Mapping[str, str]) -> str:
    """解析指定提供商的默认 Base URL（优先读取环境变量覆盖）。"""
    spec = PROVIDERS[provider].spec
    return env.get(spec.base_url_env, "").strip() or spec.default_base_url


def is_platform_available(platform: ModelPlatform) -> bool:
    """判断平台连接凭据是否满足运行要求。"""
    return bool(platform.api_key_ciphertext or not PROVIDERS[platform.provider].spec.api_key_env)


def build_connection_spec(platform: ModelPlatform) -> ProviderSpec:
    """将数据库平台记录解密并组装为运行时 ProviderSpec。"""
    spec = replace(PROVIDERS[platform.provider].spec, api_key_env="")
    if platform.base_url is not None:
        spec = replace(spec, base_url=platform.base_url)
    if platform.api_key_ciphertext:
        spec = replace(spec, api_key=decrypt_key(platform.api_key_ciphertext))
    return spec


def build_registry(
    models: list[ModelEntry],
    roles: list[RoleBinding],
    platforms: list[ModelPlatform],
    *,
    eager: bool = False,
) -> ModelRegistry:
    """按用户快照一次性构建完整的进程内 ModelRegistry。"""
    env = load_merged_env()
    raw: dict[str, Any] = {
        "providers": {},
        "models": {},
        "embeddings": {},
        "rerankers": {},
        "roles": {role.role: role.model_id for role in roles if role.role in ROLE_SPECS},
    }
    for platform in platforms:
        if not is_platform_available(platform):
            continue
        raw["providers"][str(platform.id)] = asdict(build_connection_spec(platform))

    for entry in models:
        platform_id = str(entry.platform_id)
        section = _KIND_SECTION.get(entry.kind)
        if section is None or not entry.enabled or platform_id not in raw["providers"]:
            continue
        raw[section][entry.id] = {
            "provider": platform_id,
            "upstream_name": entry.upstream_name,
            "temperature": entry.temperature,
            "max_tokens": entry.max_tokens,
            "dimensions": entry.dimensions,
            "index_key": str(entry.catalog_id),
            "disable_thinking": entry.disable_thinking,
        }
    return ModelRegistry(env=env).load_config(raw, eager=eager)


async def refresh_model_catalog(
    user_id: int | None = None,
    *,
    eager: bool = False,
    force: bool = False,
) -> None:
    """按数据库版本刷新单个或全部已缓存账号的进程内模型目录（支持单飞锁与 LISTEN 热缓存复用）。"""
    if user_id is None:
        for owner in model_registry.cached_user_ids():
            await refresh_model_catalog(owner, eager=eager, force=force)
        await model_registry.drain_retired()
        return

    if not force and _listener_healthy and model_registry.is_cached(user_id):
        return

    lock = _get_refresh_lock(user_id)
    async with lock:
        if not force and _listener_healthy and model_registry.is_cached(user_id):
            return
        async with open_session() as session:
            repo = ModelCatalogRepository(session)
            version = (await repo.revision(user_id)).version
            if version <= model_registry.version(user_id):
                return
            replacement = build_registry(
                await repo.models(user_id),
                await repo.roles(user_id),
                await repo.platforms(user_id),
                eager=eager,
            )
        model_registry.install(user_id, version, replacement)
        await model_registry.drain_retired()


async def get_user_catalog(user_id: int) -> ModelRegistry:
    """确保指定账号的模型目录已同步到最新版本并返回其 ModelRegistry。"""
    await refresh_model_catalog(user_id)
    return model_registry.for_user(user_id)


async def listen_for_model_changes() -> None:
    """通过 PostgreSQL LISTEN/NOTIFY 订阅模型目录变更并增量刷新已缓存账号。"""
    while True:
        try:
            async with await AsyncConnection.connect(
                settings.db.checkpoint_url, autocommit=True, connect_timeout=5,
            ) as connection:
                await connection.execute(f"LISTEN {CHANGE_CHANNEL}")
                await refresh_model_catalog(force=True)
                set_catalog_listener_healthy(True)
                async for notification in connection.notifies():
                    if notification.payload.isdecimal():
                        owner = int(notification.payload)
                        if model_registry.is_cached(owner):
                            await refresh_model_catalog(owner, force=True)
        except Exception:
            logger.exception("模型目录监听中断")
        finally:
            set_catalog_listener_healthy(False)
        await asyncio.sleep(2)
