# 验证真实 PostgreSQL 与 Redis 下的轮换、重放保护和 SSE 主动关闭。

from concurrent.futures import ThreadPoolExecutor  # 在 SSE 挂起期间从独立客户端登出。
import time  # 使用有界等待核对连接已注册。
from uuid import UUID, uuid4  # 解析当前登录会话并隔离测试账号。

from fastapi.testclient import TestClient  # 从 HTTP 边界校验实际 Cookie 和鉴权行为。

from app.core.security import decode_access_token  # 在测试中确认会话标识。
from app.main import app  # 使用真实 API 生命周期。


def _login(client: TestClient) -> tuple[str, str]:  # 创建独立测试账号并获取凭证。
    payload = {"username": f"auth_{uuid4().hex[:12]}", "password": "local-test-password"}  # 隔离测试用户和限流键。
    client.post("/api/auth/register", json=payload).raise_for_status()  # 持久化账户。
    response = client.post("/api/auth/login", json=payload)  # 签发真实 JWT 和刷新 Cookie。
    response.raise_for_status()  # 登录应成功。
    assert "httponly" in response.headers["set-cookie"].lower()  # 浏览器脚本无法读取刷新凭证。
    assert "refresh_token" not in response.json()  # 刷新明文仅通过 Cookie 传输。
    return response.json()["access_token"], response.cookies["agent_refresh"]  # 用于验证实际轮换与重放。


def test_refresh_rotates_and_replay_revokes_all_access_tokens() -> None:  # 核对旧凭证重放会撤销整个登录家族。
    with TestClient(app, base_url="https://testserver") as client:  # 允许测试生产 Secure Cookie。
        old_access, old_refresh = _login(client)  # 保存轮换前两个凭证。
        rotated = client.post("/api/auth/refresh")  # 使用 Cookie 正常刷新一次。
        rotated.raise_for_status()  # 首次轮换必须成功。
        access = rotated.json()["access_token"]  # 新访问令牌。
        assert rotated.cookies["agent_refresh"] != old_refresh  # 确认刷新令牌已更换。
        assert decode_access_token(access)["sid"] == decode_access_token(old_access)["sid"]  # 轮换不新建登录会话。
        assert client.get("/api/auth/me", headers={"Authorization": f"Bearer {access}"}).status_code == 200  # 新 JWT 有效。
        replay = client.post("/api/auth/refresh", headers={"Cookie": f"agent_refresh={old_refresh}"})  # 使用已经消耗的凭证。
        assert (replay.status_code, replay.json()["code"]) == (401, "REFRESH_REUSED")  # 重放触发撤销。
        for token in (old_access, access):  # 旧 JWT 和刚签发的 JWT 同时失效。
            response = client.get("/api/auth/me", headers={"Authorization": f"Bearer {token}"})  # 验证普通业务鉴权。
            assert (response.status_code, response.json()["code"]) == (401, "SESSION_REVOKED")  # 持久撤销已经生效。


def test_logout_disconnects_an_open_knowledge_stream() -> None:  # 验证既有 SSE 收到会话撤销会关闭。
    with TestClient(app, base_url="https://testserver") as client, ThreadPoolExecutor(max_workers=1) as pool:  # 同一 API 并发处理两个请求。
        token, _ = _login(client)  # 创建当前会话。
        claims = decode_access_token(token)  # 从已签名令牌读取测试身份。
        sid = UUID(claims["sid"])  # 用于确认服务器已经注册订阅。
        headers = {"Authorization": f"Bearer {token}"}  # 流以既有 JWT 建连。
        future = pool.submit(client.get, "/api/knowledge/events", headers=headers)  # 测试客户端读取直到服务端关闭。
        deadline = time.monotonic() + 3  # 确认真实 SSE 已打开。
        owner = int(claims["sub"])  # 等待业务订阅也已经注册。
        while owner not in app.state.knowledge_notifications._subscriptions and time.monotonic() < deadline:  # 等待进程绑定会话。
            time.sleep(0.01)  # 让 SSE 请求完成注册。
        assert sid in app.state.session_revocations._subscriptions  # 避免把建连前的拒绝误判为主动关闭。
        client.post("/api/auth/logout").raise_for_status()  # 提交撤销和 PostgreSQL 通知。
        response = future.result(timeout=3)  # 应立即关闭，测试时限短于回源兜底周期。
        assert response.status_code == 200  # 原连接已成功建立。
        assert "knowledge_ready" in response.text  # 服务端此前确实传过消息。
        assert client.get("/api/auth/me", headers=headers).status_code == 401  # 同一 JWT 的后续使用立即被拒。
