"""控制台接口管理与注册开关单元测试。"""

from __future__ import annotations

from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import AsyncMock, Mock

import pytest

from app.core.exceptions import ForbiddenError, NotFoundError
from app.modules.auth.models import User
from app.modules.auth.schemas import RegisterRequest
from app.modules.auth.service import AuthService
from app.modules.console import repository as console_repo
from app.modules.console import service as console_service
from app.modules.console.models import SystemSetting
from app.modules.console.schemas import ToggleManagedApiRequest
from app.modules.console.service import ConsoleService


def _actor() -> User:
    u = User(id=1, username="admin", email="admin@example.com", password_hash="hash", status="active")
    u.set_access(("admin",), ("console:access", "console:apis:read", "console:apis:write"))
    return u


@pytest.mark.asyncio
async def test_toggle_managed_api_persists_setting_and_rejects_unknown_key(monkeypatch):
    now = datetime.now(timezone.utc)
    saved = SystemSetting(key="registration_enabled", value=False, updated_at=now, updated_by=1)
    mock_upsert = AsyncMock(return_value=saved)
    monkeypatch.setattr(console_service, "upsert_system_setting", mock_upsert)

    svc = ConsoleService(Mock())
    updated = await svc.toggle_managed_api(_actor(), ToggleManagedApiRequest(key="registration_enabled", enabled=False))
    assert updated.key == "registration_enabled"
    assert updated.enabled is False
    assert updated.path == "/api/auth/register"

    with pytest.raises(NotFoundError):
        await svc.toggle_managed_api(_actor(), ToggleManagedApiRequest(key="unknown_key", enabled=False))


@pytest.mark.asyncio
async def test_register_returns_403_when_registration_disabled(monkeypatch):
    from app.modules.auth import service as auth_service_mod

    monkeypatch.setattr(auth_service_mod, "is_registration_enabled", AsyncMock(return_value=False))
    svc = AuthService(Mock())
    with pytest.raises(ForbiddenError) as exc:
        await svc.register(
            RegisterRequest(
                username="newuser",
                email="newuser@example.com",
                email_code="123456",
                password="password123",
            ),
        )
    assert exc.value.status_code == 403
    assert exc.value.code == "REGISTRATION_DISABLED"


@pytest.mark.asyncio
async def test_is_registration_enabled_defaults_true_and_reads_setting():
    session = Mock()
    session.get = AsyncMock(return_value=None)
    assert await console_repo.is_registration_enabled(session) is True

    session.get = AsyncMock(return_value=SystemSetting(key="registration_enabled", value=False))
    assert await console_repo.is_registration_enabled(session) is False


def test_schema_sql_creates_system_schema_and_settings_table():
    sql = (Path(__file__).resolve().parents[2] / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")
    assert "CREATE SCHEMA system;" in sql
    assert "CREATE TABLE system.settings" in sql
    assert "'registration_enabled'" in sql
