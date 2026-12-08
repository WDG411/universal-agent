import asyncio
from contextlib import asynccontextmanager, contextmanager
from dataclasses import replace
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

from fastapi import FastAPI, Request
from fastapi.testclient import TestClient
from psycopg import connect
import pytest

from app.core.config import settings
from app.core.exceptions import UnauthorizedError
from app.http import configure_http
from app.infra.database import close_database
from app.infra.speech import MAX_ASR_WAV_BYTES, MAX_TTS_TEXT_CHARS, SpeechProviderError
from app.modules.auth import streams
from app.modules.auth.deps import get_stream_identity
from app.modules.auth.sessions import AccessIdentity
from app.modules.models.service import ModelCatalogService, SpeechModelConnection
from app.modules.voice import router as voice_router, service as voice_service


@pytest.fixture
def voice_api(monkeypatch):
    ids = SimpleNamespace(
        voice=uuid4(), pending_voice=uuid4(), thread=uuid4(), other_thread=uuid4(), model=f"tts_{uuid4().hex}",
    )
    with connect(settings.db.checkpoint_url) as db:
        ids.owner, ids.other = [
            db.execute(
                "INSERT INTO identity.users (username, email, password_hash) VALUES (%s, %s, 'test') RETURNING id",
                (uname, f"{uname}@example.com"),
            ).fetchone()[0]
            for uname in (f"voice_api_{uuid4().hex}", f"voice_api_{uuid4().hex}")
        ]
        platform_id = db.execute(
            "INSERT INTO model_catalog.platforms (user_id, name, provider) VALUES (%s, 'Fixture', 'dashscope') RETURNING id",
            (ids.owner,),
        ).fetchone()[0]
        db.execute(
            """INSERT INTO model_catalog.models (id, user_id, display_name, upstream_name, platform_id, kind)
               VALUES (%s, %s, 'Voice test', 'cosyvoice-v3.5-flash', %s, 'tts')""",
            (ids.model, ids.owner, platform_id),
        )
        for thread, owner in ((ids.thread, ids.owner), (ids.other_thread, ids.other)):
            db.execute("INSERT INTO conversation.threads (id, user_id) VALUES (%s, %s)", (thread, owner))
        for profile, status in ((ids.voice, "ready"), (ids.pending_voice, "pending")):
            db.execute(
                """INSERT INTO identity.voice_profiles (id, user_id, model_id, name, upstream_voice_id, status)
                   VALUES (%s, %s, %s, 'Voice test', 'upstream-voice', %s)""",
                (profile, ids.owner, ids.model, status),
            )

    @asynccontextmanager
    async def lifespan(_app):
        try:
            yield
        finally:
            await close_database()

    async def identify(request: Request):
        user_id = ids.other if request.headers.get("X-Test-Account") == "other" else ids.owner
        return AccessIdentity(user_id, uuid4())

    async def audio(*_):
        yield b"frame-one"
        yield b"frame-two"

    app = FastAPI(lifespan=lifespan)
    configure_http(app)
    app.include_router(voice_router.router)
    app.dependency_overrides[get_stream_identity] = identify
    auth_check = AsyncMock(return_value=True)
    monkeypatch.setattr(streams, "_is_authorized", auth_check)
    monkeypatch.setattr(voice_router, "_limit", AsyncMock())
    connection = SpeechModelConnection(
        ids.model, "Voice test", "cosyvoice-v3.5-flash", platform_id, "https://speech.invalid", "test",
    )
    resolve = AsyncMock(return_value=connection)
    monkeypatch.setattr(ModelCatalogService, "resolve_speech_model", resolve)
    provider = SimpleNamespace(synthesize=audio, enroll=AsyncMock(return_value="new-voice"), delete_voice=AsyncMock())
    monkeypatch.setattr(voice_service, "_provider", lambda _connection: provider)
    read_reply = AsyncMock(return_value="这是最终回复。")
    app.state.voice = voice_service.VoiceService(read_reply)
    app.state.session_revocations = streams.SessionRevocations()
    try:
        with TestClient(app, backend_options={"loop_factory": asyncio.SelectorEventLoop}) as client:
            yield SimpleNamespace(
                client=client, ids=ids, provider=provider, resolve=resolve, connection=connection,
                auth_check=auth_check, read_reply=read_reply,
            )
    finally:
        with connect(settings.db.checkpoint_url) as db:
            db.execute("DELETE FROM identity.users WHERE id IN (%s, %s)", (ids.owner, ids.other))
            db.execute("DELETE FROM model_catalog.models WHERE id = %s", (ids.model,))


def test_voice_routes_enforce_ownership_and_readiness(voice_api):
    client, ids = voice_api.client, voice_api.ids
    outsider = {"X-Test-Account": "other"}
    voice = {"voice_id": str(ids.voice)}
    reply = {**voice, "thread_id": str(ids.thread), "message_id": "reviewed"}

    assert client.post("/api/voice/preview", json=voice, headers=outsider).status_code == 404
    assert client.post("/api/voice/synthesize", json=reply, headers=outsider).status_code == 404
    reply["thread_id"] = str(ids.other_thread)
    assert client.post("/api/voice/synthesize", json=reply, headers=outsider).status_code == 404
    assert client.post("/api/voice/delete", json={**voice, "local_only": True}, headers=outsider).status_code == 404
    pending = client.post("/api/voice/preview", json={"voice_id": str(ids.pending_voice)})
    assert (pending.status_code, pending.json()["code"]) == (409, "VOICE_NOT_READY")


def test_synthesis_handles_markup_and_long_final_reply(voice_api):
    ids = voice_api.ids
    request = {"voice_id": str(ids.voice), "thread_id": str(ids.thread), "message_id": "reviewed"}
    voice_api.read_reply.return_value = "---\n**[来源](#source-abc)**"
    empty = voice_api.client.post("/api/voice/synthesize", json=request)
    assert (empty.status_code, empty.json()["code"]) == (422, "VOICE_REPLY_EMPTY")

    async def audio(_model, _voice, text):
        assert len(text) <= MAX_TTS_TEXT_CHARS
        assert text.endswith("。剩余内容请查看文字回复。")
        assert "#source" not in text
        yield text.encode("utf-8")

    voice_api.read_reply.return_value = "这是审核后的回答。[来源](#source-abc)\n" + "测试段落。" * MAX_TTS_TEXT_CHARS
    voice_api.provider.synthesize = audio
    result = voice_api.client.post("/api/voice/synthesize", json=request)
    assert result.status_code == 200
    assert result.headers["content-type"] == "audio/mpeg"
    assert result.content.decode("utf-8").startswith("这是审核后的回答。")


def test_system_playback_uses_model_and_preserves_thread_ownership(voice_api):
    voice_api.resolve.return_value = replace(voice_api.connection, upstream_name="sambert-beth-v1")
    played: list[str] = []

    async def audio(model, voice, text):
        assert model == "sambert-beth-v1"
        assert voice is None
        played.append(text)
        yield b"audio"

    voice_api.provider.synthesize = audio
    client, ids = voice_api.client, voice_api.ids
    target = {"system_model_id": ids.model}
    reply = {**target, "thread_id": str(ids.thread), "message_id": "reviewed"}
    assert client.post("/api/voice/preview", json={**target, "voice_id": str(ids.voice)}).status_code == 422
    assert client.post("/api/voice/preview", json=target).content == b"audio"
    assert client.post("/api/voice/synthesize", json=reply, headers={"X-Test-Account": "other"}).status_code == 404
    assert client.post("/api/voice/synthesize", json=reply).content == b"audio"
    assert played == ["Hello, I am your AI assistant.", voice_api.read_reply.return_value]


def test_transcribe_rejects_audio_over_limit_before_resolving_model(voice_api):
    result = voice_api.client.post(
        "/api/voice/transcribe", data={"model_id": voice_api.ids.model},
        files={"audio": ("large.wav", b"\0" * (MAX_ASR_WAV_BYTES + 1), "audio/wav")},
    )
    assert (result.status_code, result.json()["code"]) == (413, "VOICE_AUDIO_TOO_LARGE")
    voice_api.resolve.assert_not_awaited()


def test_enroll_cleans_provider_voice_after_catalog_drift(voice_api):
    voice_api.resolve.side_effect = [voice_api.connection, replace(voice_api.connection, api_key="changed")]
    result = voice_api.client.post(
        "/api/voice/enroll", data={"model_id": voice_api.ids.model, "name": "Test voice"},
        files={"audio": ("sample.wav", b"test data", "audio/wav")},
    )
    assert (result.status_code, result.json()["code"]) == (409, "VOICE_MODEL_CHANGED")
    voice_api.provider.delete_voice.assert_awaited_once_with("new-voice")
    with connect(settings.db.checkpoint_url) as db:
        assert db.execute(
            "SELECT count(*) FROM identity.voice_profiles WHERE user_id = %s", (voice_api.ids.owner,),
        ).fetchone() == (2,)


def test_preview_distinguishes_revocation_empty_stream_and_provider_error(voice_api):
    request = {"voice_id": str(voice_api.ids.voice)}
    voice_api.auth_check.return_value = False
    revoked = voice_api.client.post("/api/voice/preview", json=request)
    assert (revoked.status_code, revoked.json()["code"]) == (401, "SESSION_REVOKED")

    async def empty(*_):
        for frame in ():
            yield frame

    voice_api.auth_check.return_value = True
    voice_api.provider.synthesize = empty
    result = voice_api.client.post("/api/voice/preview", json=request)
    assert (result.status_code, result.json()["code"]) == (502, "VOICE_EMPTY_AUDIO")

    closed = False

    async def fail(*args):
        nonlocal closed
        try:
            async for frame in empty(*args):
                yield frame
            raise SpeechProviderError("test provider failure")
        finally:
            closed = True

    voice_api.provider.synthesize = fail
    result = voice_api.client.post("/api/voice/preview", json=request)
    assert (result.status_code, result.json()["code"]) == (502, "SPEECH_UPSTREAM_ERROR")
    assert closed


@pytest.mark.asyncio
@pytest.mark.parametrize("revoke_session", [False, True])
async def test_audio_response_stopping_before_first_frame_releases_source(monkeypatch, revoke_session):
    started, closed = asyncio.Event(), asyncio.Event()

    async def source():
        try:
            started.set()
            await asyncio.Future()
            yield b"frame"
        finally:
            closed.set()

    monkeypatch.setattr(streams, "_is_authorized", AsyncMock(return_value=True))
    notifier = streams.SessionRevocations()
    revocation = asyncio.Event()

    @contextmanager
    def subscribe(_sid):
        yield revocation

    monkeypatch.setattr(notifier, "subscribe", subscribe)
    request = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(session_revocations=notifier)))
    identity = AccessIdentity(1, uuid4())
    response = asyncio.create_task(voice_router._audio_response(request, identity, source()))
    await asyncio.wait_for(started.wait(), timeout=2)
    if revoke_session:
        revocation.set()
        with pytest.raises(UnauthorizedError) as error:
            await asyncio.wait_for(response, timeout=2)
        assert error.value.code == "SESSION_REVOKED"
    else:
        response.cancel()
        with pytest.raises(asyncio.CancelledError):
            await response
    assert closed.is_set()
