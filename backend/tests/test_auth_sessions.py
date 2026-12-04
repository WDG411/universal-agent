# 验证真实 PostgreSQL 与 Redis 下的轮换、重放保护和 SSE 主动关闭。

from concurrent.futures import ThreadPoolExecutor
import time
from unittest.mock import AsyncMock, patch
from uuid import UUID, uuid4

from fastapi.testclient import TestClient

from app.core.security import decode_access_token
from app.main import app


def _login(client: TestClient) -> tuple[str, str]:
    username = f"auth_{uuid4().hex[:12]}"
    register_payload = {
        "username": username,
        "email": f"{username}@test.local",
        "email_code": "123456",
        "password": "local-test-password",
    }
    with patch("app.modules.auth.service.verify_and_consume_email_code", AsyncMock()):
        client.post("/api/auth/register", json=register_payload).raise_for_status()
    response = client.post("/api/auth/login", json={"username": username, "password": "local-test-password"})
    response.raise_for_status()
    assert "httponly" in response.headers["set-cookie"].lower()
    assert "refresh_token" not in response.json()
    return response.json()["access_token"], response.cookies["agent_refresh"]


def test_refresh_rotates_and_replay_revokes_all_access_tokens() -> None:
    with TestClient(app, base_url="https://testserver") as client:
        old_access, old_refresh = _login(client)
        rotated = client.post("/api/auth/refresh")
        rotated.raise_for_status()
        access = rotated.json()["access_token"]
        assert rotated.cookies["agent_refresh"] != old_refresh
        assert decode_access_token(access)["sid"] == decode_access_token(old_access)["sid"]
        assert client.get("/api/auth/me", headers={"Authorization": f"Bearer {access}"}).status_code == 200
        replay = client.post("/api/auth/refresh", headers={"Cookie": f"agent_refresh={old_refresh}"})
        assert (replay.status_code, replay.json()["code"]) == (401, "REFRESH_REUSED")
        for token in (old_access, access):
            response = client.get("/api/auth/me", headers={"Authorization": f"Bearer {token}"})
            assert (response.status_code, response.json()["code"]) == (401, "SESSION_REVOKED")


def test_logout_disconnects_an_open_knowledge_stream() -> None:
    with TestClient(app, base_url="https://testserver") as client, ThreadPoolExecutor(max_workers=1) as pool:
        token, _ = _login(client)
        claims = decode_access_token(token)
        sid = UUID(claims["sid"])
        headers = {"Authorization": f"Bearer {token}"}
        future = pool.submit(client.get, "/api/knowledge/events", headers=headers)
        deadline = time.monotonic() + 5.0
        from app.modules.auth.revocation import session_revocations

        while sid not in session_revocations._waiters and time.monotonic() < deadline:
            time.sleep(0.02)
        client.post("/api/auth/logout").raise_for_status()
        stream_response = future.result(timeout=5.0)
        assert stream_response.status_code == 200
