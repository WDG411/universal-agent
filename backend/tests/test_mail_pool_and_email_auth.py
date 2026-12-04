"""发信邮箱池故障转移调度与邮箱验证码注册单元测试。"""

from __future__ import annotations

from datetime import datetime, timezone
from unittest.mock import AsyncMock, Mock, patch
from uuid import uuid4

import pytest

from app.core.exceptions import ApplicationError, ConflictError
from app.infra.mail import dispatch_mail_from_pool, normalize_email
from app.modules.auth.models import User
from app.modules.auth.schemas import RegisterRequest, SendEmailCodeRequest
from app.modules.auth.service import AuthService
from app.modules.console.models import SystemMailAccount


def _mail_account(name: str, priority: int) -> SystemMailAccount:
    now = datetime.now(timezone.utc)
    return SystemMailAccount(
        id=uuid4(),
        name=name,
        smtp_host="smtp.example.com",
        smtp_port=465,
        use_tls=True,
        username=f"{name}@example.com",
        password_ciphertext=b"cipher",
        from_email=f"{name}@example.com",
        from_name="Universal Agent",
        enabled=True,
        priority=priority,
        created_at=now,
        updated_at=now,
    )


def test_normalize_email_lowercases_and_rejects_invalid():
    assert normalize_email("  Alice@Example.COM ") == "alice@example.com"
    with pytest.raises(ApplicationError) as exc:
        normalize_email("not-an-email")
    assert exc.value.code == "INVALID_EMAIL"


@pytest.mark.asyncio
async def test_dispatch_mail_pool_fails_over_to_second_account():
    acc1 = _mail_account("primary", 10)
    acc2 = _mail_account("backup", 20)

    class FakeScalars:
        def all(self):
            return [acc1, acc2]

    session = Mock()
    session.scalars = AsyncMock(return_value=FakeScalars())
    session.commit = AsyncMock()

    async def fake_send(account, **_kwargs):
        if account.name == "primary":
            raise RuntimeError("SMTP auth failed")

    with patch("app.infra.mail.send_mail_via_account", side_effect=fake_send):
        chosen = await dispatch_mail_from_pool(
            session,
            to_email="user@example.com",
            subject="测试",
            body_text="hello",
        )

    assert chosen == "backup"
    assert acc1.last_error == "SMTP auth failed"
    assert acc2.last_error is None
    assert acc2.last_used_at is not None


@pytest.mark.asyncio
async def test_dispatch_mail_pool_empty_raises_503():
    class EmptyScalars:
        def all(self):
            return []

    session = Mock()
    session.scalars = AsyncMock(return_value=EmptyScalars())

    with pytest.raises(ApplicationError) as exc:
        await dispatch_mail_from_pool(session, to_email="u@example.com", subject="s", body_text="b")
    assert exc.value.status_code == 503
    assert exc.value.code == "MAIL_POOL_EMPTY"


@pytest.mark.asyncio
async def test_send_register_email_code_and_register_flow():
    service = AuthService(Mock())
    service.repo.get_by_email = AsyncMock(return_value=None)
    service.repo.get_by_username = AsyncMock(return_value=None)
    created_user = User(id=7, username="charlie", email="charlie@example.com", password_hash="h", status="active")
    created_user.set_access(("user",), ())
    service.repo.create_user = AsyncMock(return_value=created_user)

    with (
        patch("app.modules.auth.service.is_registration_enabled", AsyncMock(return_value=True)),
        patch("app.modules.auth.service.ensure_email_code_not_in_cooldown", AsyncMock()),
        patch("app.modules.auth.service.dispatch_mail_from_pool", AsyncMock(return_value="primary")) as mock_dispatch,
        patch("app.modules.auth.service.store_email_code", AsyncMock()) as mock_store,
    ):
        res = await service.send_register_email_code(SendEmailCodeRequest(email="Charlie@Example.com"))
        assert res.ok is True
        assert res.cooldown_seconds == 60
        mock_dispatch.assert_awaited_once()
        mock_store.assert_awaited_once()

    with (
        patch("app.modules.auth.service.is_registration_enabled", AsyncMock(return_value=True)),
        patch("app.modules.auth.service.verify_and_consume_email_code", AsyncMock()) as mock_verify,
    ):
        info = await service.register(
            RegisterRequest(
                username="charlie",
                email="Charlie@Example.com",
                email_code="123456",
                password="password123",
            ),
        )
        assert info.username == "charlie"
        assert info.email == "charlie@example.com"
        mock_verify.assert_awaited_once_with("charlie@example.com", "123456", purpose="register")


@pytest.mark.asyncio
async def test_send_code_rejects_existing_email():
    service = AuthService(Mock())
    existing = User(id=1, username="taken", email="taken@example.com", password_hash="h", status="active")
    service.repo.get_by_email = AsyncMock(return_value=existing)

    with patch("app.modules.auth.service.is_registration_enabled", AsyncMock(return_value=True)):
        with pytest.raises(ConflictError) as exc:
            await service.send_register_email_code(SendEmailCodeRequest(email="taken@example.com"))
        assert exc.value.code == "EMAIL_ALREADY_EXISTS"
