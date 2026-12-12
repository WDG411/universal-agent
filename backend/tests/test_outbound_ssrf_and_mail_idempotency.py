"""验证统一出站 SSRF 防护（DNS 全 IP 校验 + IP 固定 + 禁重定向）、SMTP 幂等缓存去明文与轻量模型目录。"""

from __future__ import annotations

import asyncio
from datetime import datetime, timezone
import importlib
import socket
from types import SimpleNamespace
from unittest.mock import MagicMock, patch
from uuid import uuid4

import httpx
import pytest

from app.core import outbound_guard
from app.infra import idempotency as idempotency_mod
from app.infra.llm import ModelFactory, ModelSpec, ProviderSpec
from app.modules.console.schemas import CreateMailAccountRequest, MailAccountItem
from app.modules.models import router as models_router
from app.modules.models.schemas import ConsoleResponse, PlatformView

mail_router_mod = importlib.import_module("app.modules.console.routers.mail_router")


def test_validate_public_ip_blocks_private_loopback_and_v4_mapped(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(outbound_guard.settings.app, "debug", False)

    # 公网 IPv4 / IPv6 放行
    outbound_guard.validate_public_ip("1.1.1.1")
    outbound_guard.validate_public_ip("2606:4700:4700::1111")

    # 内网、回环、链路本地、IPv4 映射 IPv6 全部拦截
    for bad in ("127.0.0.1", "10.77.42.1", "192.168.1.2", "169.254.169.254", "::1", "::ffff:127.0.0.1", "::ffff:10.77.42.2"):
        with pytest.raises(ValueError):
            outbound_guard.validate_public_ip(bad)


@pytest.mark.asyncio
async def test_safe_async_transport_blocks_dns_resolving_to_private_ip(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(outbound_guard.settings.app, "debug", False)

    async def _fake_getaddrinfo(host: str, port: int, *args, **kwargs):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("10.77.42.2", port))]

    loop = asyncio.get_running_loop()
    monkeypatch.setattr(loop, "getaddrinfo", _fake_getaddrinfo)

    async with outbound_guard.create_safe_async_client() as client:
        assert client.follow_redirects is False
        with pytest.raises(httpx.ConnectError, match="出站安全校验拦截请求"):
            await client.get("https://evil.example.com/v1/models")


def test_pin_request_to_ip_preserves_host_header_and_sni() -> None:
    req = httpx.Request("GET", "https://api.example.com:8443/v1/models")
    pinned = outbound_guard._pin_request_to_ip(req, "api.example.com", "93.184.216.34")
    assert pinned.url.host == "93.184.216.34"
    assert pinned.url.port == 8443
    assert pinned.headers["host"] == "api.example.com:8443"
    # httpcore 1.x 要求 sni_hostname 为 str，传 bytes 会触发 'bytes' object has no attribute 'encode'
    assert isinstance(pinned.extensions["sni_hostname"], str)
    assert pinned.extensions["sni_hostname"] == "api.example.com"


def test_llm_strategies_inject_safe_http_clients() -> None:
    captured: list[dict[str, object]] = []

    def _fake_init(**kwargs):
        captured.append(kwargs)
        return MagicMock()

    with patch("app.infra.llm.factory.init_chat_model", side_effect=_fake_init):
        ModelFactory.create(
            ModelSpec(name="gpt-4o", provider="openai"),
            ProviderSpec(name="openai", model_provider="openai", api_key_env="OPENAI_API_KEY"),
            {"OPENAI_API_KEY": "sk-test"},
        )
        ModelFactory.create(
            ModelSpec(name="qwen3", provider="ollama"),
            ProviderSpec(name="ollama", model_provider="ollama", base_url_env="OLLAMA_BASE_URL"),
            {"OLLAMA_BASE_URL": "http://127.0.0.1:11434"},
        )

    openai_kwargs = captured[0]
    assert isinstance(openai_kwargs["http_client"], httpx.Client)
    assert isinstance(openai_kwargs["http_async_client"], httpx.AsyncClient)
    assert openai_kwargs["http_client"].follow_redirects is False
    assert openai_kwargs["http_async_client"].follow_redirects is False

    ollama_kwargs = captured[1]
    assert ollama_kwargs["sync_client_kwargs"]["follow_redirects"] is False
    assert isinstance(ollama_kwargs["sync_client_kwargs"]["transport"], outbound_guard.SafeSyncHTTPTransport)
    assert isinstance(ollama_kwargs["async_client_kwargs"]["transport"], outbound_guard.SafeAsyncHTTPTransport)


@pytest.mark.asyncio
async def test_create_mail_account_idempotency_never_stores_plaintext_password(monkeypatch: pytest.MonkeyPatch) -> None:
    stored_redis_values: dict[str, str] = {}

    class _FakeRedis:
        async def get(self, key: str):
            return stored_redis_values.get(key)

        async def set(self, key: str, value: str, *, ex: int | None = None, nx: bool = False):
            if nx and key in stored_redis_values:
                return False
            stored_redis_values[key] = value
            return True

        async def delete(self, key: str):
            stored_redis_values.pop(key, None)

    fake_redis = _FakeRedis()
    monkeypatch.setattr(idempotency_mod, "get_redis", lambda: fake_redis)

    secret_pwd = "super-secret-smtp-auth-code-999"
    now = datetime.now(timezone.utc)
    created_item = MailAccountItem(
        id=uuid4(),
        name="测试邮箱",
        smtp_host="smtp.qq.com",
        smtp_port=465,
        use_tls=True,
        username="bot@qq.com",
        password=secret_pwd,
        from_email="bot@qq.com",
        from_name="Universal Agent",
        enabled=True,
        priority=100,
        last_used_at=None,
        last_error=None,
        created_at=now,
        updated_at=now,
    )

    class _FakeService:
        def __init__(self) -> None:
            self.calls = 0

        async def create_mail_account(self, actor, req):
            self.calls += 1
            return created_item

    svc = _FakeService()
    actor = SimpleNamespace(id=1)
    req = CreateMailAccountRequest(
        name="测试邮箱",
        smtp_host="smtp.qq.com",
        smtp_port=465,
        use_tls=True,
        username="bot@qq.com",
        password=secret_pwd,
        from_email="bot@qq.com",
        from_name="Universal Agent",
        enabled=True,
        priority=100,
    )

    first = await mail_router_mod.create_mail_account(
        request=req, actor=actor, service=svc, idempotency_key="idem-mail-1", client_pubkey=None,
    )
    second = await mail_router_mod.create_mail_account(
        request=req, actor=actor, service=svc, idempotency_key="idem-mail-1", client_pubkey=None,
    )

    assert svc.calls == 1
    assert first.password is None
    assert second.password is None
    # 关键断言：Redis 幂等缓存中绝不能出现明文 SMTP 密码
    assert stored_redis_values
    assert all(secret_pwd not in raw for raw in stored_redis_values.values())


@pytest.mark.asyncio
async def test_models_list_strips_api_key_when_include_secrets_false() -> None:
    platform = PlatformView(
        id=uuid4(),
        name="百炼",
        provider="dashscope",
        base_url="https://dashscope.aliyuncs.com/compatible-mode/v1",
        has_api_key=True,
        api_key="sk-should-not-leak-on-summary",
    )
    console_resp = ConsoleResponse(
        can_manage=True,
        platforms=[platform],
        models=[],
        roles=[],
        providers=[],
    )

    class _FakeCatalogService:
        async def get_console(self, _user):
            return console_resp

    resp = await models_router.console(
        user=SimpleNamespace(id=1),
        service=_FakeCatalogService(),
        include_secrets=False,
        client_pubkey=None,
    )
    assert resp.platforms[0].has_api_key is True
    assert resp.platforms[0].api_key is None


def test_validate_public_ip_always_blocks_cgnat_even_in_debug(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(outbound_guard.settings.app, "debug", True)
    # 调试模式下私有内网允许，但 CGNAT 100.64.0.0/10 始终阻断
    outbound_guard.validate_public_ip("127.0.0.1")
    for cgnat_ip in ("100.64.0.1", "100.100.100.100", "100.127.255.254"):
        with pytest.raises(ValueError, match="CGNAT"):
            outbound_guard.validate_public_ip(cgnat_ip)


def test_send_smtp_sync_validates_host_and_passes_tls_context(monkeypatch: pytest.MonkeyPatch) -> None:
    import ssl
    from app.infra import mail as mail_mod

    monkeypatch.setattr(outbound_guard.settings.app, "debug", False)
    with pytest.raises(ValueError, match="非公网"):
        mail_mod._send_smtp_sync(
            host="127.0.0.1",
            port=465,
            use_tls=True,
            username="u",
            password="p",
            from_email="a@example.com",
            from_name="Bot",
            to_email="b@example.com",
            subject="s",
            body_text="b",
        )

    captured: dict[str, object] = {}

    class _FakeSmtpSsl:
        def __init__(self, host, port, *, timeout=None, context=None):
            captured["ssl_context"] = context

        def __enter__(self):
            return self

        def __exit__(self, *args):
            return False

        def login(self, u, p):
            pass

        def sendmail(self, f, t, m):
            pass

    monkeypatch.setattr(mail_mod, "validate_outbound_host", lambda host, port: "93.184.216.34")
    monkeypatch.setattr(mail_mod.smtplib, "SMTP_SSL", _FakeSmtpSsl)
    mail_mod._send_smtp_sync(
        host="smtp.example.com",
        port=465,
        use_tls=True,
        username="u",
        password="p",
        from_email="a@example.com",
        from_name="Bot",
        to_email="b@example.com",
        subject="s",
        body_text="b",
    )
    assert isinstance(captured["ssl_context"], ssl.SSLContext)

    captured_starttls: dict[str, object] = {}

    class _FakeSmtpPlain:
        def __init__(self, host, port, *, timeout=None):
            pass

        def __enter__(self):
            return self

        def __exit__(self, *args):
            return False

        def ehlo(self):
            pass

        def starttls(self, *, context=None):
            captured_starttls["starttls_context"] = context

        def login(self, u, p):
            pass

        def sendmail(self, f, t, m):
            pass

    monkeypatch.setattr(mail_mod.smtplib, "SMTP", _FakeSmtpPlain)
    mail_mod._send_smtp_sync(
        host="smtp.example.com",
        port=587,
        use_tls=True,
        username="u",
        password="p",
        from_email="a@example.com",
        from_name="Bot",
        to_email="b@example.com",
        subject="s",
        body_text="b",
    )
    assert isinstance(captured_starttls["starttls_context"], ssl.SSLContext)


@pytest.mark.asyncio
async def test_console_mail_service_blocks_private_smtp_host(monkeypatch: pytest.MonkeyPatch) -> None:
    from unittest.mock import AsyncMock
    from app.core.exceptions import ApplicationError
    from app.modules.console.mail_service import ConsoleMailService
    from app.modules.console.schemas import TestMailAccountRequest, UpdateMailAccountRequest

    monkeypatch.setattr(outbound_guard.settings.app, "debug", False)
    repo = MagicMock()
    svc = ConsoleMailService(repo)
    actor = SimpleNamespace(id=1)

    with pytest.raises(ApplicationError) as exc_create:
        await svc.create_mail_account(
            actor,
            CreateMailAccountRequest(
                name="bad",
                smtp_host="127.0.0.1",
                smtp_port=465,
                use_tls=True,
                username="u",
                password="p",
                from_email="a@example.com",
            ),
        )
    assert exc_create.value.code == "INVALID_SMTP_HOST"
    assert exc_create.value.status_code == 422

    fake_record = SimpleNamespace(id=uuid4(), smtp_host="169.254.169.254", smtp_port=25, name="meta")
    repo.get_mail_account = AsyncMock(return_value=fake_record)
    with pytest.raises(ApplicationError) as exc_update:
        await svc.update_mail_account(
            actor,
            UpdateMailAccountRequest(
                id=fake_record.id,
                name="bad2",
                smtp_host="10.0.0.1",
                smtp_port=587,
                use_tls=True,
                username="u",
                from_email="a@example.com",
            ),
        )
    assert exc_update.value.code == "INVALID_SMTP_HOST"

    with pytest.raises(ApplicationError) as exc_test:
        await svc.test_mail_account(
            actor,
            TestMailAccountRequest(id=fake_record.id, to_email="dest@example.com"),
        )
    assert exc_test.value.code == "INVALID_SMTP_HOST"
