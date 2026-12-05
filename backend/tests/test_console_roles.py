"""RBAC 角色管理、细粒度权限校验与用户角色分配单元测试。"""

from __future__ import annotations

from datetime import datetime, timezone

import pytest

from app.core.exceptions import ConflictError, NotFoundError
from app.modules.auth.models import Role, User
from app.modules.console.repository import pick_primary_role
from app.modules.console.schemas import (
    ConsoleUserItem,
    CreateRoleRequest,
    DeleteRoleRequest,
    RoleItem,
    SetUserRolesRequest,
    UpdateRoleRequest,
)
from app.modules.console.service import ADMIN_CORE_PERMISSIONS, ConsoleService


def _make_user(user_id: int, username: str) -> User:
    return User(id=user_id, username=username, email=f"{username}@example.com", password_hash="hash", status="active")


class FakeRoleRepo:
    def __init__(self) -> None:
        now = datetime.now(timezone.utc)
        self.permissions = {
            "console:access",
            "console:users:read",
            "console:users:write",
            "console:users:assign_roles",
            "console:roles:read",
            "console:roles:write",
            "console:apis:read",
            "console:apis:write",
            "console:announcements:read",
            "console:announcements:write",
            "console:mail:read",
            "console:mail:write",
        }
        self.roles: dict[str, Role] = {
            "admin": Role(code="admin", name="管理员", description="内置管理员", is_system=True, created_at=now),
            "user": Role(code="user", name="普通用户", description="内置用户", is_system=True, created_at=now),
            "ops": Role(code="ops", name="运营", description="公告运营", is_system=False, created_at=now),
        }
        self.role_perms: dict[str, set[str]] = {
            "admin": set(self.permissions),
            "user": set(),
            "ops": {"console:access", "console:announcements:read", "console:announcements:write"},
        }
        self.users: dict[int, User] = {
            1: _make_user(1, "admin"),
            2: _make_user(2, "alice"),
        }
        self.user_roles: dict[int, list[str]] = {
            1: ["admin"],
            2: ["user"],
        }

    async def get_role(self, code: str) -> Role | None:
        return self.roles.get(code)

    async def existing_permission_codes(self, codes: set[str]) -> set[str]:
        return codes & self.permissions

    async def existing_role_codes(self, codes: set[str]) -> set[str]:
        return codes & set(self.roles.keys())

    async def create_role(self, *, code: str, name: str, description: str, permissions: list[str]) -> RoleItem:
        now = datetime.now(timezone.utc)
        role = Role(code=code, name=name, description=description, is_system=False, created_at=now)
        self.roles[code] = role
        self.role_perms[code] = set(permissions)
        return RoleItem(
            code=code,
            name=name,
            description=description,
            is_system=False,
            permissions=sorted(permissions),
            user_count=0,
            created_at=now,
        )

    async def update_role(self, role: Role, *, name: str, description: str, permissions: list[str]) -> RoleItem:
        role.name = name
        role.description = description
        self.role_perms[role.code] = set(permissions)
        return RoleItem(
            code=role.code,
            name=role.name,
            description=role.description,
            is_system=role.is_system,
            permissions=sorted(permissions),
            user_count=0,
            created_at=role.created_at,
        )

    async def delete_role(self, role: Role) -> None:
        self.roles.pop(role.code, None)
        self.role_perms.pop(role.code, None)

    async def get_user(self, user_id: int) -> User | None:
        return self.users.get(user_id)

    async def get_user_roles(self, user_id: int) -> list[str]:
        return list(self.user_roles.get(user_id, []))

    async def count_users_with_role(self, role_code: str) -> int:
        return sum(1 for roles in self.user_roles.values() if role_code in roles)

    async def set_user_roles(self, user_id: int, role_codes: list[str]) -> None:
        primary = pick_primary_role(role_codes)
        self.user_roles[user_id] = [primary]

    async def get_user_item(self, user_id: int) -> ConsoleUserItem | None:
        user = self.users.get(user_id)
        if user is None:
            return None
        primary = pick_primary_role(self.user_roles.get(user_id, []))
        return ConsoleUserItem(
            id=user.id,
            username=user.username,
            email=user.email,
            status="active",
            role=primary,
            roles=[primary],
            active_sessions=0,
            created_at=datetime.now(timezone.utc),
        )


def _service() -> tuple[ConsoleService, FakeRoleRepo]:
    svc = ConsoleService(session=None)  # type: ignore[arg-type]
    repo = FakeRoleRepo()
    svc.repo = repo  # type: ignore[assignment]
    return svc, repo


@pytest.mark.asyncio
async def test_create_update_delete_custom_role():
    svc, _ = _service()
    actor = _make_user(1, "admin")

    created = await svc.create_role(
        actor,
        CreateRoleRequest(
            code="auditor",
            name="只读审计",
            description="仅查看用户与公告",
            permissions=["console:access", "console:users:read", "console:announcements:read"],
        ),
    )
    assert created.code == "auditor"
    assert created.is_system is False
    assert "console:users:read" in created.permissions

    updated = await svc.update_role(
        actor,
        UpdateRoleRequest(
            code="auditor",
            name="审计专员",
            description="只读权限",
            permissions=["console:access", "console:users:read"],
        ),
    )
    assert updated.name == "审计专员"
    assert updated.permissions == ["console:access", "console:users:read"]

    await svc.delete_role(actor, DeleteRoleRequest(code="auditor"))


@pytest.mark.asyncio
async def test_forbids_deleting_system_role_and_stripping_admin_core_permissions():
    svc, _ = _service()
    actor = _make_user(1, "admin")

    with pytest.raises(ConflictError) as exc:
        await svc.delete_role(actor, DeleteRoleRequest(code="admin"))
    assert exc.value.code == "CANNOT_DELETE_SYSTEM_ROLE"

    with pytest.raises(ConflictError) as exc2:
        await svc.update_role(
            actor,
            UpdateRoleRequest(code="admin", name="管理员", description="test", permissions=["console:access"]),
        )
    assert exc2.value.code == "ADMIN_CORE_PERMISSION_REQUIRED"

    updated = await svc.update_role(
        actor,
        UpdateRoleRequest(
            code="admin",
            name="超级管理员",
            description="保留核心权限",
            permissions=sorted(ADMIN_CORE_PERMISSIONS),
        ),
    )
    assert updated.name == "超级管理员"


@pytest.mark.asyncio
async def test_set_user_roles_enforces_single_role_and_protects_admin():
    svc, repo = _service()
    actor = _make_user(1, "admin")

    with pytest.raises(ConflictError) as exc:
        await svc.set_user_roles(actor, SetUserRolesRequest(user_id=1, role_codes=["user"]))
    assert exc.value.code == "CANNOT_REVOKE_OWN_ADMIN"

    updated = await svc.set_user_roles(actor, SetUserRolesRequest(user_id=2, role_codes=["user", "ops"]))
    assert updated.role == "ops"
    assert updated.roles == ["ops"]

    other_actor = _make_user(99, "super")
    with pytest.raises(ConflictError) as exc2:
        await svc.set_user_roles(other_actor, SetUserRolesRequest(user_id=1, role_codes=["user"]))
    assert exc2.value.code == "LAST_ADMIN_REQUIRED"

    with pytest.raises(NotFoundError) as exc3:
        await svc.set_user_roles(actor, SetUserRolesRequest(user_id=2, role_codes=["ghost"]))
    assert exc3.value.code == "ROLE_NOT_FOUND"
    assert repo.user_roles[2] == ["ops"]
