# 安卓发布 Webhook 与实时推送中心单元测试。

from __future__ import annotations

import asyncio
from types import SimpleNamespace

from fastapi import FastAPI
from fastapi.testclient import TestClient
import pytest

from app.core.config import settings
from app.http import configure_http
import app.modules.app_updates.router as app_updates_module
from app.modules.auth.deps import get_current_user


def _make_app() -> FastAPI:
    app = FastAPI()
    configure_http(app)
    app.include_router(app_updates_module.router)
    app.dependency_overrides[get_current_user] = lambda: SimpleNamespace(id=1, username="tester")
    return app


def _sample_payload(build_number: int = 42) -> dict[str, object]:
    return {
        "build_number": build_number,
        "version_name": f"0.1.{build_number}",
        "title": f"Android Dev Build #{build_number} (abc1234)",
        "notes": "- test build",
        "apk_url": "https://github.com/WDG411/universal-agent/releases/download/android-dev/universal-agent-android-dev.apk",
        "apk_size_bytes": 12345678,
        "sha": "abc1234",
        "published_at": "2026-12-09T18:00:00Z",
    }


def test_webhook_returns_503_when_secret_unconfigured(monkeypatch: pytest.MonkeyPatch) -> None:
    app_updates_module.release_hub.reset()
    monkeypatch.setattr(settings.app, "deploy_secret", "")
    client = TestClient(_make_app())

    resp = client.post("/api/app/android-release/webhook", json=_sample_payload())
    assert resp.status_code == 503
    assert resp.json()["code"] == "DEPLOY_SECRET_UNCONFIGURED"


def test_webhook_rejects_invalid_secret(monkeypatch: pytest.MonkeyPatch) -> None:
    app_updates_module.release_hub.reset()
    monkeypatch.setattr(settings.app, "deploy_secret", "top-deploy-secret")
    client = TestClient(_make_app())

    resp = client.post(
        "/api/app/android-release/webhook",
        json=_sample_payload(),
        headers={"X-Webhook-Secret": "wrong-secret"},
    )
    assert resp.status_code == 401
    assert resp.json()["code"] == "INVALID_WEBHOOK_SECRET"


def test_webhook_publishes_and_latest_returns_release(monkeypatch: pytest.MonkeyPatch) -> None:
    app_updates_module.release_hub.reset()
    monkeypatch.setattr(settings.app, "deploy_secret", "top-deploy-secret")
    client = TestClient(_make_app())

    resp = client.post(
        "/api/app/android-release/webhook",
        json=_sample_payload(build_number=55),
        headers={"X-Webhook-Secret": "top-deploy-secret"},
    )
    assert resp.status_code == 200
    assert resp.json() == {"ok": True, "build_number": 55, "subscribers": 0}

    latest = client.get("/api/app/android-release/latest")
    assert latest.status_code == 200
    assert latest.json()["build_number"] == 55
    assert latest.json()["version_name"] == "0.1.55"


def test_release_hub_wakes_active_subscribers() -> None:
    app_updates_module.release_hub.reset()

    async def _run() -> None:
        with app_updates_module.release_hub.subscribe() as pending:
            assert not pending.is_set()
            count = await app_updates_module.release_hub.publish(
                app_updates_module.AndroidReleasePayload(**_sample_payload(build_number=66))
            )
            assert count == 1
            assert pending.is_set()

    asyncio.run(_run())


def test_webhook_rejects_untrusted_apk_url(monkeypatch: pytest.MonkeyPatch) -> None:
    app_updates_module.release_hub.reset()
    monkeypatch.setattr(settings.app, "deploy_secret", "top-deploy-secret")
    client = TestClient(_make_app())
    bad = _sample_payload(build_number=77)
    bad["apk_url"] = "https://evil.example.com/app.apk"
    resp = client.post(
        "/api/app/android-release/webhook",
        json=bad,
        headers={"X-Webhook-Secret": "top-deploy-secret"},
    )
    assert resp.status_code == 422
