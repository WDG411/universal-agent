"""控制台公告管理服务单元测试。"""

from __future__ import annotations

from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import AsyncMock, Mock
from uuid import uuid4

import pytest

from app.core.exceptions import NotFoundError
from app.modules.auth.models import User
from app.modules.console.models import SystemAnnouncement
from app.modules.console.schemas import (
    CreateAnnouncementRequest,
    DeleteAnnouncementRequest,
    ToggleAnnouncementRequest,
    UpdateAnnouncementRequest,
)
from app.modules.console.service import ConsoleService


def _actor() -> User:
    u = User(id=1, username="admin", password_hash="hash", status="active")
    u.set_access(("admin",), ("console:access", "system:settings:write"))
    return u


@pytest.mark.asyncio
async def test_announcement_crud_lifecycle_and_404():
    svc = ConsoleService(Mock())
    aid = uuid4()
    now = datetime.now(timezone.utc)
    row = SystemAnnouncement(
        id=aid,
        title="系统维护",
        content="今晚 23:00 升级维护",
        level="warning",
        published=True,
        created_by=1,
        created_at=now,
        updated_at=now,
    )

    svc.repo.create_announcement = AsyncMock(return_value=row)
    created = await svc.create_announcement(
        _actor(),
        CreateAnnouncementRequest(title="系统维护", content="今晚 23:00 升级维护", level="warning", published=True),
    )
    assert created.id == aid
    assert created.published is True

    svc.repo.get_announcement = AsyncMock(return_value=row)
    svc.repo.toggle_announcement = AsyncMock(return_value=row)
    toggled = await svc.toggle_announcement(_actor(), ToggleAnnouncementRequest(id=aid, published=False))
    assert toggled.id == aid

    svc.repo.get_announcement = AsyncMock(return_value=None)
    with pytest.raises(NotFoundError) as exc:
        await svc.update_announcement(
            _actor(),
            UpdateAnnouncementRequest(id=uuid4(), title="x", content="y", level="info", published=False),
        )
    assert exc.value.code == "ANNOUNCEMENT_NOT_FOUND"

    with pytest.raises(NotFoundError):
        await svc.delete_announcement(_actor(), DeleteAnnouncementRequest(id=uuid4()))


def test_schema_sql_creates_system_announcements_table():
    sql = (Path(__file__).resolve().parents[2] / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")
    assert "CREATE TABLE system.announcements" in sql
    assert "ix_announcements_published_updated" in sql
