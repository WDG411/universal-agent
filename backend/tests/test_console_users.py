"""控制台用户管理服务单元测试。"""

from __future__ import annotations

from datetime import datetime, timezone
from unittest.mock import AsyncMock, Mock

import pytest

from app.core.exceptions import ConflictError, NotFoundError
from app.modules.auth.models import User
from app.modules.console.schemas import (
    ConsoleUserItem,
    DeleteUserRequest,
    RevokeUserSessionsRequest,
    SetUserStatusRequest,
    UpdateUserRequest,
)
from app.modules.console.service import ConsoleService


def _actor(uid: int = 1) -> User:
    u = User(id=uid, username="admin", email="admin@example.com", password_hash="hash", status="active")
    u.set_access(
        ("admin",),
        ("console:access", "console:users:read", "console:users:write", "console:users:assign_roles"),
    )
    return u


@pytest.mark.asyncio
async def test_admin_cannot_disable_self():
    service = ConsoleService(Mock())
    with pytest.raises(ConflictError) as exc:
        await service.set_user_status(_actor(1), SetUserStatusRequest(user_id=1, status="disabled"))
    assert exc.value.status_code == 409
    assert exc.value.code == "CANNOT_DISABLE_SELF"


@pytest.mark.asyncio
async def test_disable_user_updates_status_and_revokes_sessions():
    service = ConsoleService(Mock())
    target = User(id=2, username="alice", email="alice@example.com", password_hash="hash", status="active")
    now = datetime.now(timezone.utc)
    service.repo.get_user = AsyncMock(return_value=target)
    service.repo.set_user_status = AsyncMock(return_value=2)
    service.repo.get_user_item = AsyncMock(
        return_value=ConsoleUserItem(
            id=2,
            username="alice",
            email="alice@example.com",
            status="disabled",
            role="user",
            roles=["user"],
            active_sessions=0,
            created_at=now,
        ),
    )

    updated = await service.set_user_status(_actor(1), SetUserStatusRequest(user_id=2, status="disabled"))
    assert updated.status == "disabled"
    assert updated.active_sessions == 0
    service.repo.set_user_status.assert_awaited_once_with(target, "disabled")


@pytest.mark.asyncio
async def test_update_user_resets_password_and_revokes_other_user_login_sessions():
    service = ConsoleService(Mock())
    target = User(id=2, username="alice", email="alice@example.com", password_hash="old-hash", status="active")
    now = datetime.now(timezone.utc)
    service.repo.get_user = AsyncMock(return_value=target)
    service.repo.get_user_by_username = AsyncMock(return_value=None)
    service.repo.get_user_by_email = AsyncMock(return_value=None)
    service.repo.existing_role_codes = AsyncMock(return_value={"ops"})
    service.repo.get_user_roles = AsyncMock(return_value=["user"])
    service.repo.update_user = AsyncMock(return_value=1)
    service.repo.get_user_item = AsyncMock(
        return_value=ConsoleUserItem(
            id=2,
            username="alice_new",
            email="alice_new@example.com",
            status="active",
            role="ops",
            roles=["ops"],
            active_sessions=0,
            created_at=now,
        ),
    )

    updated = await service.update_user(
        _actor(1),
        UpdateUserRequest(
            user_id=2,
            username="alice_new",
            email="Alice_New@Example.com",
            role_code="ops",
            status="active",
            password="newpassword123",
        ),
    )
    assert updated.username == "alice_new"
    assert updated.email == "alice_new@example.com"
    assert updated.role == "ops"
    call_kwargs = service.repo.update_user.await_args.kwargs
    assert call_kwargs["email"] == "alice_new@example.com"
    assert call_kwargs["password_hash"] and call_kwargs["password_hash"] != "newpassword123"
    assert call_kwargs["revoke_sessions"] is True


@pytest.mark.asyncio
async def test_update_user_rejects_duplicate_username_and_email():
    service = ConsoleService(Mock())
    target = User(id=2, username="alice", email="alice@example.com", password_hash="hash", status="active")
    other = User(id=3, username="bob", email="bob@example.com", password_hash="hash", status="active")
    service.repo.get_user = AsyncMock(return_value=target)
    service.repo.get_user_by_username = AsyncMock(return_value=other)

    with pytest.raises(ConflictError) as exc:
        await service.update_user(
            _actor(1),
            UpdateUserRequest(user_id=2, username="bob", email="alice@example.com", role_code="user", status="active"),
        )
    assert exc.value.code == "USERNAME_TAKEN"

    service.repo.get_user_by_username = AsyncMock(return_value=None)
    service.repo.get_user_by_email = AsyncMock(return_value=other)
    with pytest.raises(ConflictError) as exc2:
        await service.update_user(
            _actor(1),
            UpdateUserRequest(user_id=2, username="alice", email="bob@example.com", role_code="user", status="active"),
        )
    assert exc2.value.code == "EMAIL_TAKEN"


@pytest.mark.asyncio
async def test_revoke_sessions_returns_count_and_checks_existence():
    service = ConsoleService(Mock())
    service.repo.get_user = AsyncMock(return_value=None)
    with pytest.raises(NotFoundError) as exc:
        await service.revoke_user_sessions(_actor(1), RevokeUserSessionsRequest(user_id=99))
    assert exc.value.status_code == 404

    target = User(id=3, username="bob", email="bob@example.com", password_hash="hash", status="active")
    service.repo.get_user = AsyncMock(return_value=target)
    service.repo.revoke_user_sessions = AsyncMock(return_value=3)
    res = await service.revoke_user_sessions(_actor(1), RevokeUserSessionsRequest(user_id=3))
    assert res.ok is True
    assert res.revoked_sessions == 3


@pytest.mark.asyncio
async def test_delete_user_enforces_guards_and_deletes_target():
    service = ConsoleService(Mock())
    with pytest.raises(ConflictError) as exc_self:
        await service.delete_user(_actor(1), DeleteUserRequest(user_id=1))
    assert exc_self.value.code == "CANNOT_DELETE_SELF"

    service.repo.get_user = AsyncMock(return_value=None)
    with pytest.raises(NotFoundError):
        await service.delete_user(_actor(1), DeleteUserRequest(user_id=99))

    other_admin = User(id=2, username="admin2", email="admin2@example.com", password_hash="hash", status="active")
    service.repo.get_user = AsyncMock(return_value=other_admin)
    service.repo.get_user_roles = AsyncMock(return_value=["admin"])
    service.repo.count_users_with_role = AsyncMock(return_value=1)
    with pytest.raises(ConflictError) as exc_last:
        await service.delete_user(_actor(1), DeleteUserRequest(user_id=2))
    assert exc_last.value.code == "LAST_ADMIN_REQUIRED"

    normal_user = User(id=3, username="charlie", email="charlie@example.com", password_hash="hash", status="active")
    service.repo.get_user = AsyncMock(return_value=normal_user)
    service.repo.get_user_roles = AsyncMock(return_value=["user"])
    service.repo.delete_user = AsyncMock(return_value=1)
    await service.delete_user(_actor(1), DeleteUserRequest(user_id=3))
    service.repo.delete_user.assert_awaited_once_with(normal_user)


@pytest.mark.asyncio
async def test_users_repository_delete_user_uses_checkpoint_schema_prefix(monkeypatch: pytest.MonkeyPatch):
    from unittest.mock import patch
    from app.modules.console.users_repository import ConsoleUsersRepository

    executed_sqls: list[str] = []

    class _FakeResult:
        def __init__(self, rows):
            self._rows = rows

        def all(self):
            return self._rows

    class _FakeScalars:
        def __init__(self, vals):
            self._vals = vals

        def all(self):
            return self._vals

    class _FakeSession:
        def __init__(self) -> None:
            self.deleted = []
            self.committed = False
            self._scalars_calls = 0
            self._exec_calls = 0

        async def scalars(self, _stmt):
            self._scalars_calls += 1
            if self._scalars_calls == 1:
                return _FakeScalars(["tid-1", "tid-2"])
            if self._scalars_calls == 2:
                return _FakeScalars([])
            return _FakeScalars([])

        async def execute(self, stmt, params=None):
            sql = str(stmt)
            executed_sqls.append(sql)
            self._exec_calls += 1
            if "FROM conversation.threads" in sql:
                return _FakeResult([("tid-1",), ("tid-2",)])
            return _FakeResult([])

        async def delete(self, obj):
            self.deleted.append(obj)

        async def commit(self):
            self.committed = True

    session = _FakeSession()
    repo = ConsoleUsersRepository()
    repo.session = session
    monkeypatch.setattr(repo, "_revoke_active_sessions_in_tx", AsyncMock(return_value=[]))
    monkeypatch.setattr(repo, "_cleanup_external_user_assets", AsyncMock())

    target = User(id=99, username="delme", email="delme@example.com", password_hash="hash", status="active")
    with (
        patch("app.modules.console.users_repository.cache_delete", AsyncMock()),
        patch("app.modules.console.users_repository.cache_sessions_revoked", AsyncMock()),
    ):
        await repo.delete_user(target)

    assert session.committed is True
    assert target in session.deleted
    assert any("DELETE FROM checkpoint.checkpoint_writes WHERE thread_id = ANY(:tids)" in s for s in executed_sqls)
    assert any("DELETE FROM checkpoint.checkpoint_blobs WHERE thread_id = ANY(:tids)" in s for s in executed_sqls)
    assert any("DELETE FROM checkpoint.checkpoints WHERE thread_id = ANY(:tids)" in s for s in executed_sqls)
    assert not any("DELETE FROM checkpoint_writes " in s for s in executed_sqls)
