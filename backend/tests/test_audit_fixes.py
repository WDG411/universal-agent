"""全量审核修复项专项单测：统一主密钥兼容解密、全链路语速透传、/health/ready 真实探针与音色缓存 LRU 上限。"""

from __future__ import annotations

from base64 import urlsafe_b64encode
from contextlib import asynccontextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import time
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

from cryptography.fernet import Fernet
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from fastapi.testclient import TestClient
import pytest

import sys
import types
if "mineru" not in sys.modules:
    _m = types.ModuleType("mineru")
    _m.MinerU = object
    _m.PageLimitError = type("PageLimitError", (Exception,), {})
    sys.modules["mineru"] = _m

from app.core import crypto, security
from app.core.config import settings
from app.infra.speech.dashscope import DashScopeSpeech
from app.infra.speech.registry import TTSModelSpec
from app.infra.speech.ws_protocol import DuplexWebSocketTTSStrategy, SambertWebSocketTTSStrategy
from app.main import create_app
from app.modules.voice.schemas import PlaybackRequest
from app.modules.voice.service import VoiceService, _enforce_voice_cache_limit


def test_unified_app_secret_encrypts_and_decrypts_legacy_ciphertexts(monkeypatch):
    """新写入统一使用 APP_SECRET_KEY，同时可无痛解密历史独立 MODEL_API_KEY_ENCRYPTION_SECRET 产生的密文。"""
    primary = "unified-app-secret-2026-main"
    legacy = "legacy-independent-model-secret-old"
    monkeypatch.setattr(settings.jwt, "secret_key", primary)
    monkeypatch.setattr(settings.model_credentials, "secret", legacy)

    # 1. 新加密走统一主密钥
    token = crypto.encrypt_key("sk-new-secret")
    assert crypto.decrypt_key(token) == "sk-new-secret"
    # 即使后续清空历史独立密钥，新密文依然正常解密
    monkeypatch.setattr(settings.model_credentials, "secret", "")
    assert crypto.decrypt_key(token) == "sk-new-secret"

    # 2. 用历史独立密钥构造的存量 Fernet 密文，在配置了旧密钥时仍可平滑解密
    monkeypatch.setattr(settings.model_credentials, "secret", legacy)
    legacy_fernet_key = sha256(b"agent-react:model-api-key:v1\0" + legacy.encode("utf-8")).digest()
    legacy_token = Fernet(urlsafe_b64encode(legacy_fernet_key)).encrypt(b"sk-legacy-db-row")
    assert crypto.decrypt_key(legacy_token) == "sk-legacy-db-row"

    # 3. 用户可逆密码：新写入走统一主密钥，历史独立密钥加密的密码也能正常校验和解密
    pw_hash = security.hash_password("MyPass!123")
    assert security.decrypt_password(pw_hash) == "MyPass!123"
    assert security.verify_password("MyPass!123", pw_hash)

    legacy_aes_key = sha256(b"agent-react:user-password:aesgcm:v1\0" + legacy.encode("utf-8")).digest()
    nonce = b"0123456789ab"
    ct = AESGCM(legacy_aes_key).encrypt(nonce, b"LegacyPass!456", None)
    legacy_pw = f"aesgcm${urlsafe_b64encode(nonce + ct).decode('ascii')}"
    assert security.decrypt_password(legacy_pw) == "LegacyPass!456"
    assert security.verify_password("LegacyPass!456", legacy_pw)


@pytest.mark.asyncio
async def test_dashscope_ws_strategies_send_clamped_rate():
    """百炼 CosyVoice / Sambert WebSocket 协议必须下发 rate 语速字段并夹紧至 [0.5, 2.0]。"""
    sent_payloads: list[dict] = []

    class FakeSocket:
        def __init__(self) -> None:
            self._task_id = ""
            self._step = 0

        async def send(self, message: str) -> None:
            data = json.loads(message)
            sent_payloads.append(data)
            if data["header"]["action"] == "run-task":
                self._task_id = data["header"]["task_id"]

        async def recv(self) -> str | bytes:
            self._step += 1
            if self._step == 1:
                return json.dumps({"header": {"event": "task-started", "task_id": self._task_id}})
            if self._step == 2:
                return b"MP3AUDIO"
            return json.dumps({"header": {"event": "task-finished", "task_id": self._task_id}})

    @asynccontextmanager
    async def connect_ws():
        yield FakeSocket()

    cosy_spec = TTSModelSpec(name="cosyvoice-v3.5-flash", family="cosyvoice", sample_rate=22050, system_preview=None)
    chunks = [c async for c in DuplexWebSocketTTSStrategy().synthesize(cosy_spec, "v-1", "你好", connect_ws, speed=1.35)]
    assert chunks == [b"MP3AUDIO"]
    assert sent_payloads[0]["payload"]["parameters"]["rate"] == 1.35

    sent_payloads.clear()
    sambert_spec = TTSModelSpec(name="sambert-zhichu-v1", family="sambert", sample_rate=16000, system_preview="试听")
    chunks = [c async for c in SambertWebSocketTTSStrategy().synthesize(sambert_spec, None, "你好", connect_ws, speed=2.5)]
    assert chunks == [b"MP3AUDIO"]
    assert sent_payloads[0]["payload"]["parameters"]["rate"] == 2.0


@pytest.mark.asyncio
async def test_voice_service_forwards_speed_to_dashscope(monkeypatch):
    """VoiceService 合成云端个人音色时必须把 speed 完整透传给 DashScopeSpeech.synthesize。"""
    captured: dict[str, object] = {}

    class FakeProvider:
        async def synthesize(self, model: str, voice: str | None, text: str, *, speed: float = 1.0):
            captured.update(model=model, voice=voice, text=text, speed=speed)
            yield b"fake-mp3"

    service = VoiceService(AsyncMock(return_value="测试回复"))
    voice_id = uuid4()
    profile = SimpleNamespace(
        id=voice_id,
        model_id="tts-cosy",
        name="my_cloud_voice",
        upstream_voice_id="cosy-voice-123",
        status="ready",
    )
    model = SimpleNamespace(id="tts-cosy", upstream_name="cosyvoice-v3.5-flash", base_url="https://dashscope.aliyuncs.com", api_key="k")

    from app.modules.voice import service as voice_service_mod

    @asynccontextmanager
    async def fake_open_session():
        yield object()

    monkeypatch.setattr(voice_service_mod, "open_session", fake_open_session)
    monkeypatch.setattr(voice_service_mod.VoiceProfileRepository, "get_owned", AsyncMock(return_value=profile))
    monkeypatch.setattr(service, "_voice_model", AsyncMock(return_value=(profile, model)))
    monkeypatch.setattr(voice_service_mod, "_provider", lambda _m: FakeProvider())
    monkeypatch.setattr(voice_service_mod, "record_model_quota_usage", AsyncMock())

    stream, media_type = await service.preview(1, PlaybackRequest(voice_id=voice_id, speed=1.4, text="测试语速"))
    assert media_type == "audio/mpeg"
    audio = b"".join([chunk async for chunk in stream])
    assert audio == b"fake-mp3"
    assert captured["speed"] == 1.4
    assert captured["voice"] == "cosy-voice-123"


def test_readiness_endpoint_reports_ok_and_degraded(monkeypatch):
    """/health/ready 必须真实探测 PG/Redis/MinIO/Milvus，MinIO 故障时返回 503。"""
    from app import main as main_mod
    from app.infra import database as db_mod
    from app.infra import object_storage as storage_mod
    from app.infra import redis as redis_mod

    app = create_app()
    fake_redis = SimpleNamespace(ping=AsyncMock(return_value=True))
    fake_storage = SimpleNamespace(check_health=AsyncMock(return_value=None))

    monkeypatch.setattr(db_mod, "check_database", AsyncMock(return_value=None))
    monkeypatch.setattr(redis_mod, "get_redis", lambda: fake_redis)
    monkeypatch.setattr(storage_mod, "get_object_storage", lambda: fake_storage)
    monkeypatch.setattr(main_mod, "_probe_milvus_tcp", AsyncMock(return_value=None))

    client = TestClient(app)
    resp = client.get("/health/ready")
    assert resp.status_code == 200
    body = resp.json()
    assert body["status"] == "ok"
    assert body["checks"] == {"postgres": "ok", "redis": "ok", "minio": "ok", "milvus": "ok"}

    # 模拟 MinIO 未启动
    fake_storage.check_health = AsyncMock(side_effect=ConnectionRefusedError("minio down"))
    resp_down = client.get("/health/ready")
    assert resp_down.status_code == 503
    body_down = resp_down.json()
    assert body_down["status"] == "degraded"
    assert body_down["checks"]["minio"].startswith("error:")
    assert body_down["checks"]["postgres"] == "ok"


def test_voice_cache_lru_eviction(tmp_path: Path):
    """音色缓存超过容量上限时，应按最近访问时间淘汰最旧目录并保留当前活跃目录。"""
    cache_root = tmp_path / "cache"
    old_dir = cache_root / "1" / "old_voice"
    mid_dir = cache_root / "1" / "mid_voice"
    new_dir = cache_root / "1" / "new_voice"
    for idx, directory in enumerate((old_dir, mid_dir, new_dir)):
        directory.mkdir(parents=True)
        (directory / "model.bin").write_bytes(b"x" * 1000)
        ts = time.time() - (300 - idx * 100)
        os.utime(directory, (ts, ts))

    _enforce_voice_cache_limit(cache_root, max_bytes=2200, keep_dir=new_dir)
    assert not old_dir.exists()
    assert mid_dir.exists()
    assert new_dir.exists()


@pytest.mark.asyncio
async def test_system_voices_excludes_user_api_sambert_models(monkeypatch):
    """系统音色列表仅保留内置免费音色，不得混入用户配置的付费 API（如 sambert-*）。"""
    from app.modules.voice import service as voice_service_mod

    @asynccontextmanager
    async def fake_open_session():
        yield object()

    sambert_opt = SimpleNamespace(
        id="tts-sambert-beth",
        display_name="sambert-beth-v1",
        upstream_name="sambert-beth-v1",
        quota_total=None,
        quota_used=0,
        quota_remaining=None,
        quota_reset_policy=None,
        quota_expires_at=None,
        quota_exhausted=False,
    )
    cosy_opt = SimpleNamespace(
        id="tts-cosy",
        display_name="CosyVoice",
        upstream_name="cosyvoice-v3.5-flash",
        quota_total=None,
        quota_used=0,
        quota_remaining=None,
        quota_reset_policy=None,
        quota_expires_at=None,
        quota_exhausted=False,
    )

    class FakeCatalog:
        def __init__(self, _session):
            pass

        async def list_speech_models(self, _user_id, kind):
            return [sambert_opt, cosy_opt] if kind == "tts" else []

    class FakeVoiceRepo:
        def __init__(self, _session):
            pass

        async def list_owned(self, _user_id):
            return []

    monkeypatch.setattr(voice_service_mod, "open_session", fake_open_session)
    monkeypatch.setattr(voice_service_mod, "ModelCatalogService", FakeCatalog)
    monkeypatch.setattr(voice_service_mod, "VoiceProfileRepository", FakeVoiceRepo)

    cfg = await VoiceService(AsyncMock()).config(1)
    system_ids = [item.id for item in cfg.system_voices]
    assert "tts-sambert-beth" not in system_ids
    assert all(item.is_free for item in cfg.system_voices)
    assert [item.id for item in cfg.tts_models] == ["tts-cosy"]


@pytest.mark.asyncio
async def test_edge_tts_failure_raises_without_silent_fallback(monkeypatch):
    """Edge TTS 失败时必须直接明确报错，不得静默切换为华研音色。"""
    from app.core.exceptions import ApplicationError
    from app.infra.speech import BUILTIN_EDGE_VOICES, SpeechProviderError
    from app.modules.voice import service as voice_service_mod

    async def broken_edge(_voice, _text, *, speed=1.0):
        raise SpeechProviderError("Edge 语音接口连接超时")
        yield b""  # pragma: no cover

    monkeypatch.setattr(voice_service_mod, "synthesize_edge_tts", broken_edge)
    svc = VoiceService(AsyncMock())
    with pytest.raises(ApplicationError, match="Edge 语音接口连接超时") as exc_info:
        await svc.preview(1, PlaybackRequest(system_model_id=BUILTIN_EDGE_VOICES[0].id, text="你好"))
    assert exc_info.value.status_code == 502


@pytest.mark.asyncio
async def test_auth_login_supports_username_or_email(monkeypatch):
    """登录接口支持用户名或邮箱（邮箱不区分大小写）。"""
    from app.modules.auth.schemas import LoginRequest
    from app.modules.auth.service import AuthService

    pw_hash = security.hash_password("Secret!2026")
    fake_user = SimpleNamespace(
        id=42,
        username="alice",
        email="alice@example.com",
        password_hash=pw_hash,
        status="active",
    )

    svc = AuthService(session=object())  # type: ignore[arg-type]
    svc.repo.get_by_username = AsyncMock(side_effect=lambda u: fake_user if u == "alice" else None)
    svc.repo.get_by_email = AsyncMock(side_effect=lambda e: fake_user if e == "alice@example.com" else None)
    svc.sessions.create = AsyncMock(return_value=SimpleNamespace(response=SimpleNamespace(user=fake_user)))

    res_user = await svc.login(LoginRequest(username="alice", password="Secret!2026"))
    assert res_user.response.user.id == 42

    res_email = await svc.login(LoginRequest(username="Alice@Example.COM", password="Secret!2026"))
    assert res_email.response.user.id == 42
    svc.repo.get_by_email.assert_awaited_once_with("alice@example.com")
