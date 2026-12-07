"""验证 Redis 热点缓存（两层解耦 RBAC、有效公告/系统配置、百炼配额）命中、精准失效与故障降级。"""

from datetime import datetime, timezone
from types import SimpleNamespace
from unittest.mock import AsyncMock, MagicMock, patch
from uuid import uuid4

import pytest
from redis.exceptions import RedisError

from app.infra import redis as redis_infra
from app.modules.auth.models import User
from app.modules.auth.repository import load_user_access
from app.modules.console.repository import (
    ConsoleRepository,
    REGISTRATION_ENABLED_KEY,
    is_registration_enabled,
    upsert_system_setting,
)
from app.modules.console.service import ConsoleService
from app.modules.models.bailian_client import BailianModelLimit
from app.modules.models.credentials import encrypt_key
from app.modules.models.schemas import PlatformQuotaQuery
from app.modules.models.service import ModelCatalogService


class FakeRedis:
    """进程内假 Redis，用于验证缓存读写、批量 mget、精准 delete 与异常降级。"""

    def __init__(self, *, fail: bool = False) -> None:
        self.store: dict[str, str] = {}
        self.fail = fail

    def _guard(self) -> None:
        if self.fail:
            raise RedisError("simulated redis outage")

    async def get(self, key: str) -> str | None:
        self._guard()
        return self.store.get(key)

    async def mget(self, keys: list[str]) -> list[str | None]:
        self._guard()
        return [self.store.get(k) for k in keys]

    async def set(self, key: str, value: str, ex: int | None = None, nx: bool = False) -> bool:
        self._guard()
        if nx and key in self.store:
            return False
        self.store[key] = value
        return True

    async def delete(self, *keys: str) -> int:
        self._guard()
        removed = 0
        for key in keys:
            if key in self.store:
                del self.store[key]
                removed += 1
        return removed


def _make_user(user_id: int = 42) -> User:
    return User(id=user_id, username="tester", email="tester@example.com", password_hash="x", status="active")


@pytest.mark.asyncio
async def test_rbac_two_layer_cache_hit_and_o1_invalidation(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = FakeRedis()
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    db = AsyncMock()
    role_scalars = MagicMock()
    role_scalars.all.return_value = ["editor"]
    db.scalars.return_value = role_scalars

    perm_result = MagicMock()
    perm_result.all.return_value = [
        ("editor", "console:access"),
        ("editor", "console:announcements:write"),
    ]
    db.execute.return_value = perm_result

    # 1. 首次加载：未命中缓存，回源 DB 并分别写入 user_roles 与 role_perms 两层缓存
    user1 = _make_user(42)
    await load_user_access(db, user1)
    assert user1.roles == ["editor"]
    assert user1.permissions == ["console:access", "console:announcements:write"]
    assert db.scalars.await_count == 1
    assert db.execute.await_count == 1
    assert redis_infra.rbac_user_roles_key(42) in fake.store
    assert redis_infra.rbac_role_perms_key("editor") in fake.store

    # 2. 二次加载：完全命中两层 Redis 缓存，零 DB 查询
    user2 = _make_user(42)
    await load_user_access(db, user2)
    assert user2.roles == ["editor"]
    assert user2.permissions == ["console:access", "console:announcements:write"]
    assert db.scalars.await_count == 1
    assert db.execute.await_count == 1

    # 3. 修改角色权限：仅删除 role_perms 键（O(1) 失效），user_roles 缓存继续复用
    await redis_infra.cache_delete(redis_infra.rbac_role_perms_key("editor"))
    perm_result.all.return_value = [("editor", "console:access")]
    user3 = _make_user(42)
    await load_user_access(db, user3)
    assert user3.permissions == ["console:access"]
    assert db.scalars.await_count == 1  # user_roles 仍走 Redis
    assert db.execute.await_count == 2  # 仅回源一次 role_permissions

    # 4. 修改用户角色：仅删除 user_roles 键（O(1) 失效），若目标角色权限已缓存则零 role_permissions 查询
    await redis_infra.cache_delete(redis_infra.rbac_user_roles_key(42))
    user4 = _make_user(42)
    await load_user_access(db, user4)
    assert db.scalars.await_count == 2
    assert db.execute.await_count == 2  # role_perms 仍走 Redis


@pytest.mark.asyncio
async def test_rbac_cache_degrades_gracefully_on_redis_outage(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = FakeRedis(fail=True)
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    db = AsyncMock()
    role_scalars = MagicMock()
    role_scalars.all.return_value = ["user"]
    db.scalars.return_value = role_scalars
    perm_result = MagicMock()
    perm_result.all.return_value = []
    db.execute.return_value = perm_result

    user = _make_user(7)
    await load_user_access(db, user)
    assert user.roles == ["user"]
    assert user.permissions == []


@pytest.mark.asyncio
async def test_active_announcements_cache_and_invalidation(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = FakeRedis()
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    now = datetime.now(timezone.utc)
    ann_id = uuid4()
    row = SimpleNamespace(
        id=ann_id,
        title="系统维护通知",
        content="今晚 23:00 升级",
        level="warning",
        published=True,
        created_at=now,
        updated_at=now,
    )

    session = AsyncMock()
    service = ConsoleService(session)
    service.repo.list_announcements = AsyncMock(return_value=[row])

    # 首次查询走 DB 并写入缓存
    first = await service.list_announcements(published_only=True)
    assert len(first) == 1
    assert first[0].title == "系统维护通知"
    assert service.repo.list_announcements.await_count == 1
    assert redis_infra.active_announcements_key() in fake.store

    # 二次查询命中缓存，不再查 DB
    second = await service.list_announcements(published_only=True)
    assert len(second) == 1
    assert second[0].id == ann_id
    assert service.repo.list_announcements.await_count == 1

    # 通过 repository 切换公告状态后缓存自动失效
    repo = ConsoleRepository(session)
    await repo.toggle_announcement(row, False)
    assert redis_infra.active_announcements_key() not in fake.store


@pytest.mark.asyncio
async def test_registration_setting_cache_and_invalidation(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = FakeRedis()
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    session = AsyncMock()
    session.get.return_value = SimpleNamespace(key=REGISTRATION_ENABLED_KEY, value=False)

    assert await is_registration_enabled(session) is False
    assert session.get.await_count == 1
    assert redis_infra.system_setting_key(REGISTRATION_ENABLED_KEY) in fake.store

    # 命中缓存，不查 DB
    assert await is_registration_enabled(session) is False
    assert session.get.await_count == 1

    # 更新系统配置后缓存立即失效
    await upsert_system_setting(session, REGISTRATION_ENABLED_KEY, True, updated_by=1)
    assert redis_infra.system_setting_key(REGISTRATION_ENABLED_KEY) not in fake.store


@pytest.mark.asyncio
async def test_bailian_quotas_cache_and_force_refresh(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = FakeRedis()
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    platform_id = uuid4()
    platform = SimpleNamespace(
        id=platform_id,
        user_id=1,
        provider="dashscope",
        base_url="https://dashscope.aliyuncs.com/compatible-mode/v1",
        api_key_ciphertext=encrypt_key("sk-test-key"),
    )
    user = _make_user(1)
    session = AsyncMock()
    service = ModelCatalogService(session)
    service._get_platform = AsyncMock(return_value=platform)
    service.bailian._get_platform = service._get_platform
    service.repo.platform_model_names = AsyncMock(return_value={"qwen-plus"})

    remote_models = [
        SimpleNamespace(
            model="qwen-plus",
            name="Qwen Plus",
            context_window=131072,
            max_input_tokens=129024,
            max_output_tokens=8192,
            prices=(),
        ),
    ]
    limits = {
        "qwen-plus": BailianModelLimit(
            model="qwen-plus",
            request_limit=600,
            request_limit_period=60,
            usage_limit=None,
            usage_limit_field=None,
            usage_limit_period=None,
            workspace_request_limit=None,
            workspace_usage_limit=None,
        ),
    }

    fetch_models = AsyncMock(return_value=remote_models)
    fetch_limits = AsyncMock(return_value=limits)

    with patch("app.modules.models.bailian_service.BailianCatalogClient") as client_cls:
        client_cls.return_value.fetch_models = fetch_models
        client_cls.return_value.fetch_limits = fetch_limits

        # 1. 首次查询：调用上游并写入缓存
        resp1 = await service.get_bailian_quotas(user, PlatformQuotaQuery(id=platform_id))
        assert len(resp1.models) == 1
        assert resp1.models[0].model == "qwen-plus"
        assert fetch_models.await_count == 1
        assert redis_infra.bailian_quotas_key(platform_id) in fake.store

        # 2. 二次查询：命中 Redis 缓存，不请求上游
        resp2 = await service.get_bailian_quotas(user, PlatformQuotaQuery(id=platform_id))
        assert resp2.models[0].request_limit == 600
        assert fetch_models.await_count == 1

        # 3. 强制刷新：绕过缓存重新拉取上游并回填
        resp3 = await service.get_bailian_quotas(user, PlatformQuotaQuery(id=platform_id, force_refresh=True))
        assert resp3.models[0].model == "qwen-plus"
        assert fetch_models.await_count == 2
