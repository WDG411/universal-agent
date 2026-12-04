"""RBAC 权限模型、依赖校验与默认注册角色单元测试。"""

from __future__ import annotations

from pathlib import Path

import pytest

from app.core.exceptions import ForbiddenError
from app.modules.auth.deps import require_permission, require_role
from app.modules.auth.models import User, UserRole
from app.modules.auth.repository import AuthRepository, DEFAULT_USER_ROLE
from app.modules.auth.schemas import UserInfo


def _make_user(username: str, roles: tuple[str, ...], permissions: tuple[str, ...]) -> User:
    user = User(id=1, username=username, password_hash="hash", status="active")
    user.set_access(roles, permissions)
    return user


@pytest.mark.asyncio
async def test_require_permission_allows_admin_and_forbids_normal_user():
    guard = require_permission("console:access")
    admin = _make_user("admin", ("admin",), ("console:access", "system:settings:write"))
    normal = _make_user("alice", ("user",), ())

    assert await guard(user=admin) is admin
    with pytest.raises(ForbiddenError) as exc:
        await guard(user=normal)
    assert exc.value.status_code == 403
    assert exc.value.code == "PERMISSION_DENIED"


@pytest.mark.asyncio
async def test_require_role_allows_matching_role_and_forbids_others():
    guard = require_role("admin")
    admin = _make_user("admin", ("admin",), ("console:access",))
    normal = _make_user("bob", ("user",), ())

    assert await guard(user=admin) is admin
    with pytest.raises(ForbiddenError) as exc:
        await guard(user=normal)
    assert exc.value.status_code == 403
    assert exc.value.code == "PERMISSION_DENIED"


def test_user_info_serializes_roles_and_permissions():
    admin = _make_user("admin", ("admin",), ("console:access", "system:settings:write"))
    info = UserInfo.model_validate(admin)
    assert info.roles == ["admin"]
    assert info.permissions == ["console:access", "system:settings:write"]


@pytest.mark.asyncio
async def test_create_user_always_assigns_default_user_role():
    added: list[object] = []

    class FakeSession:
        def add(self, obj):
            added.append(obj)

        async def flush(self):
            for obj in added:
                if isinstance(obj, User):
                    obj.id = 42

        async def commit(self):
            return None

        async def refresh(self, _obj):
            return None

    user = await AuthRepository(FakeSession()).create_user("newbie", "hashed")  # type: ignore[arg-type]
    assert user.roles == [DEFAULT_USER_ROLE]
    assert user.permissions == []
    role_rows = [obj for obj in added if isinstance(obj, UserRole)]
    assert len(role_rows) == 1
    assert role_rows[0].user_id == 42
    assert role_rows[0].role_code == "user"


def test_schema_sql_defines_clean_rbac_tables_without_is_admin():
    sql = (Path(__file__).resolve().parents[2] / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")
    assert "is_admin" not in sql
    for expected in (
        "CREATE TABLE identity.roles",
        "CREATE TABLE identity.permissions",
        "CREATE TABLE identity.role_permissions",
        "CREATE TABLE identity.user_roles",
        "'console:access'",
        "('admin', 'console:access')",
    ):
        assert expected in sql
