"""控制台用户管理服务单元测试。"""

from __future__ import annotations

from datetime import datetime, timezone
from unittest.mock import AsyncMock, Mock

import pytest

from app.core.exceptions import ConflictError, NotFoundError
from app.modules.auth.models import User
from app.modules.console.schemas import (
    ConsoleUserItem,
    RevokeUserSessionsRequest,
    SetUserStatusRequest,
)
from app.modules.console.service import ConsoleService


def _actor(uid: int = 1) -> User:
    u = User(id=uid, username="admin", password_hash="hash", status="active")
    u.set_access(("admin",), ("console:access", "system:settings:write"))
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
    target = User(id=2, username="alice", password_hash="hash", status="active")
    now = datetime.now(timezone.utc)
    service.repo.get_user = AsyncMock(return_value=target)
    service.repo.set_user_status = AsyncMock(return_value=2)
    service.repo.get_user_item = AsyncMock(
        return_value=ConsoleUserItem(
            id=2, username="alice", status="disabled", roles=["user"], active_sessions=0, created_at=now,
        ),
    )

    updated = await service.set_user_status(_actor(1), SetUserStatusRequest(user_id=2, status="disabled"))
    assert updated.status == "disabled"
    assert updated.active_sessions == 0
    service.repo.set_user_status.assert_awaited_once_with(target, "disabled")


@pytest.mark.asyncio
async def test_revoke_sessions_returns_count_and_checks_existence():
    service = ConsoleService(Mock())
    service.repo.get_user = AsyncMock(return_value=None)
    with pytest.raises(NotFoundError) as exc:
        await service.revoke_user_sessions(_actor(1), RevokeUserSessionsRequest(user_id=99))
    assert exc.value.status_code == 404

    target = User(id=3, username="bob", password_hash="hash", status="active")
    service.repo.get_user = AsyncMock(return_value=target)
    service.repo.revoke_user_sessions = AsyncMock(return_value=3)
    res = await service.revoke_user_sessions(_actor(1), RevokeUserSessionsRequest(user_id=3))
    assert res.ok is True
    assert res.revoked_sessions == 3
