"""Batch A 安全、可靠性与基础设施加固专项单元测试（SEC-02..SEC-07, REL-01..REL-07, INF-01/INF-02）。"""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, MagicMock

import pytest

from app.core.config import AppSettings, JWTSettings, Settings
from app.core.crypto import seal_secret_for_client
from app.core.exceptions import ApplicationError
from app.core.outbound_guard import validate_public_ip
from app.infra import mail as mail_infra
from app.infra.object_storage import ObjectStorage
from app.modules.auth.router import _client_ip
from app.modules.voice.router import _get_or_build_sensevoice_zip
from app.modules.voice.ws_stream import _check_ws_origin


def test_sec02_fail_closed_when_pubkey_omitted():
    assert seal_secret_for_client("super-secret", None) is None
    assert seal_secret_for_client("super-secret", "") is None
    assert seal_secret_for_client("super-secret", "   ") is None
    with pytest.raises(ApplicationError) as exc_info:
        seal_secret_for_client("super-secret", "malformed-key")
    assert exc_info.value.status_code == 400
    assert exc_info.value.code == "INVALID_CLIENT_PUBKEY"


def test_sec03_production_secret_and_jwt_algorithm_validation():
    with pytest.raises(ValueError, match="32"):
        Settings(
            app=AppSettings(APP_NAME="a", APP_HOST="127.0.0.1", APP_PORT=8000, APP_DEBUG=False),
            jwt=JWTSettings(APP_SECRET_KEY="too-short-secret", JWT_ALGORITHM="HS256"),
        )
    with pytest.raises(ValueError, match="dev-only"):
        Settings(
            app=AppSettings(APP_NAME="a", APP_HOST="127.0.0.1", APP_PORT=8000, APP_DEBUG=False),
            jwt=JWTSettings(
                APP_SECRET_KEY="dev-only-change-me-in-production-32bytes-secret",
                JWT_ALGORITHM="HS256",
            ),
        )
    with pytest.raises(ValueError):
        JWTSettings(APP_SECRET_KEY="x" * 40, JWT_ALGORITHM="none")  # type: ignore[arg-type]

    valid = Settings(
        app=AppSettings(APP_NAME="a", APP_HOST="127.0.0.1", APP_PORT=8000, APP_DEBUG=False),
        jwt=JWTSettings(APP_SECRET_KEY="k" * 48, JWT_ALGORITHM="HS256"),
    )
    assert valid.jwt.algorithm == "HS256"


def test_sec04_ws_origin_conditional_check():
    # 原生客户端无 Origin 头应放行
    native_ws = SimpleNamespace(
        headers={},
        url=SimpleNamespace(scheme="wss", netloc="example.com"),
    )
    _check_ws_origin(native_ws)  # type: ignore[arg-type]

    # 同源浏览器 Origin 放行
    same_origin_ws = SimpleNamespace(
        headers={"origin": "https://example.com"},
        url=SimpleNamespace(scheme="wss", netloc="example.com"),
    )
    _check_ws_origin(same_origin_ws)  # type: ignore[arg-type]

    # 跨站未授权 Origin 拒绝
    evil_ws = SimpleNamespace(
        headers={"origin": "https://evil.attacker.test"},
        url=SimpleNamespace(scheme="wss", netloc="example.com"),
    )
    with pytest.raises(ApplicationError) as exc_info:
        _check_ws_origin(evil_ws)  # type: ignore[arg-type]
    assert exc_info.value.status_code == 403
    assert exc_info.value.code == "WS_ORIGIN_FORBIDDEN"


def test_sec05_cgnat_and_non_global_ips_blocked(monkeypatch: pytest.MonkeyPatch):
    # CGNAT 100.64.0.0/10 即使在 debug 模式下也必须阻断
    with pytest.raises(ValueError):
        validate_public_ip("100.64.0.1", allow_private_in_debug=True)
    with pytest.raises(ValueError):
        validate_public_ip("::ffff:100.64.0.1", allow_private_in_debug=True)
    # 生产模式下私有/回环也必须阻断
    with pytest.raises(ValueError):
        validate_public_ip("10.0.0.1", allow_private_in_debug=False)
    with pytest.raises(ValueError):
        validate_public_ip("127.0.0.1", allow_private_in_debug=False)
    # 公网 IP 放行
    validate_public_ip("8.8.8.8", allow_private_in_debug=False)


@pytest.mark.asyncio
async def test_sec06_atomic_email_cooldown_and_release(monkeypatch: pytest.MonkeyPatch):
    fake_redis = MagicMock()
    fake_redis.set = AsyncMock(side_effect=[True, False])
    fake_redis.ttl = AsyncMock(return_value=45)
    fake_redis.delete = AsyncMock(return_value=1)
    monkeypatch.setattr(mail_infra, "get_redis", lambda: fake_redis)

    await mail_infra.acquire_email_code_cooldown("alice@example.com")
    fake_redis.set.assert_awaited_once()
    _, kwargs = fake_redis.set.call_args
    assert kwargs.get("nx") is True
    assert kwargs.get("ex") == mail_infra.EMAIL_CODE_COOLDOWN_SECONDS

    with pytest.raises(ApplicationError) as exc_info:
        await mail_infra.acquire_email_code_cooldown("alice@example.com")
    assert exc_info.value.status_code == 429
    assert exc_info.value.code == "EMAIL_CODE_COOLDOWN"

    await mail_infra.release_email_code_cooldown("alice@example.com")
    fake_redis.delete.assert_awaited_once()


def test_sec07_client_ip_ignores_spoofed_xff_from_untrusted_peer():
    # 来自公网直连客户端伪造的 X-Forwarded-For 必须被忽略
    direct_req = SimpleNamespace(
        client=SimpleNamespace(host="198.51.100.25"),
        headers={"x-forwarded-for": "1.2.3.4", "x-real-ip": "5.6.7.8"},
    )
    assert _client_ip(direct_req) == "198.51.100.25"  # type: ignore[arg-type]

    # 来自本机回环反代（Nginx）时采信 X-Real-IP
    proxied_req = SimpleNamespace(
        client=SimpleNamespace(host="127.0.0.1"),
        headers={"x-real-ip": "203.0.113.9", "x-forwarded-for": "1.2.3.4, 203.0.113.9"},
    )
    assert _client_ip(proxied_req) == "203.0.113.9"  # type: ignore[arg-type]


def test_rel03_sensevoice_zip_cached_in_voice_tmp_dir(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    from app.core.config import settings

    model_dir = tmp_path / "sensevoice"
    model_dir.mkdir()
    a1 = model_dir / "model.int8.onnx"
    a2 = model_dir / "tokens.txt"
    a1.write_bytes(b"fake-onnx-data")
    a2.write_text("a\nb\n", encoding="utf-8")

    monkeypatch.setattr(settings.voice, "storage_dir", str(tmp_path / "voice_cache"))
    zip1 = _get_or_build_sensevoice_zip([a1, a2])
    assert zip1.is_file()
    assert zip1.parent == settings.voice.tmp_path
    mtime1 = zip1.stat().st_mtime

    zip2 = _get_or_build_sensevoice_zip([a1, a2])
    assert zip2 == zip1
    assert zip2.stat().st_mtime == mtime1


def test_rel07_batch_remove_objects_fallback():
    removed_keys: list[str] = []

    class SimpleClient:
        def remove_object(self, bucket: str, key: str) -> None:
            removed_keys.append(f"{bucket}/{key}")

    store = ObjectStorage(client=SimpleClient())
    count = store.remove_objects_batch_sync("kb", ["a.pdf", "b.pdf"])
    assert count == 2
    assert removed_keys == ["kb/a.pdf", "kb/b.pdf"]


def test_inf01_inf02_docker_compose_hardening():
    root = Path(__file__).resolve().parents[2]
    compose = (root / "deploy/docker-compose.yml").read_text(encoding="utf-8")
    assert "RELEASE.2022-10-24" not in compose
    assert "minio/minio:RELEASE.2025-" in compose
    assert 'profiles: ["debug"]' in compose
