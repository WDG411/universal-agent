"""Unit tests for Bailian Base URL normalization and console Redis cache behavior."""

from __future__ import annotations

from datetime import datetime, timezone
from types import SimpleNamespace
from uuid import uuid4

from pydantic import ValidationError
import pytest

from app.modules.console import mail_service
from app.modules.models.schemas import PlatformCreate


@pytest.mark.parametrize(
    "raw_url",
    [
        "ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com",
        "https://ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com",
        "https://ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com/",
        "https://ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com/api/v1",
        "https://ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com/api/v1/",
        "https://ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
    ],
)
def test_dashscope_base_url_normalizes_all_three_bailian_formats(raw_url: str) -> None:
    payload = PlatformCreate(name="百炼专属空间", provider="dashscope", base_url=raw_url)
    assert str(payload.base_url) == "https://ws-95w2c0m778sgnnc8.cn-beijing.maas.aliyuncs.com/compatible-mode/v1"


def test_non_dashscope_base_url_preserves_path_and_rejects_credentials() -> None:
    payload = PlatformCreate(name="自建 OpenAI 网关", provider="openai", base_url="api.example.com/v1")
    assert str(payload.base_url) == "https://api.example.com/v1"

    with pytest.raises(ValidationError):
        PlatformCreate(name="非法", provider="dashscope", base_url="https://user:pass@example.com/v1")


def test_mail_cache_stores_ciphertext_not_plaintext(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(mail_service, "decrypt_key", lambda raw: raw.decode("utf-8").removeprefix("ENC:"))
    now = datetime.now(timezone.utc)
    record = SimpleNamespace(
        id=uuid4(),
        name="主发信箱",
        smtp_host="mail.199431.xyz",
        smtp_port=465,
        use_tls=True,
        username="noreply@199431.xyz",
        password_ciphertext=b"ENC:super-secret-smtp-pass",
        from_email="noreply@199431.xyz",
        from_name="Universal Agent",
        enabled=True,
        priority=10,
        last_used_at=None,
        last_error=None,
        created_at=now,
        updated_at=now,
    )
    cached_entry = mail_service._serialize_mail_cache_entry(record)
    assert cached_entry["password"] is None
    assert "super-secret-smtp-pass" not in str(cached_entry)

    restored = mail_service._deserialize_mail_cache_entry(cached_entry)
    assert restored.password == "super-secret-smtp-pass"
    assert restored.name == "主发信箱"
