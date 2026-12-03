from contextlib import asynccontextmanager
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock
from uuid import uuid4

import pytest

from app.core.exceptions import ApplicationError, NotFoundError
from app.infra.speech import SpeechProviderError
from app.modules.voice import service


@pytest.fixture
def deletion(monkeypatch):
    voice_id = uuid4()
    profile = SimpleNamespace(model_id="protected-voice-model", upstream_voice_id="remote-fixture")
    session = SimpleNamespace(commit=AsyncMock())
    repo = SimpleNamespace(get_owned=AsyncMock(return_value=profile), delete=AsyncMock(return_value=True))
    catalog = SimpleNamespace(lock_for_speech=AsyncMock(), resolve_speech_model=AsyncMock())
    provider = SimpleNamespace(delete_voice=AsyncMock())

    @asynccontextmanager
    async def open_session():
        yield session

    monkeypatch.setattr(service, "open_session", open_session)
    monkeypatch.setattr(service, "VoiceProfileRepository", Mock(return_value=repo))
    monkeypatch.setattr(service, "ModelCatalogService", Mock(return_value=catalog))
    monkeypatch.setattr(service, "_provider", Mock(return_value=provider))
    return SimpleNamespace(
        svc=service.VoiceService(AsyncMock()),
        user_id=42,
        voice_id=voice_id,
        session=session,
        repo=repo,
        catalog=catalog,
        provider=provider,
    )


@pytest.mark.asyncio
async def test_remote_confirmation_precedes_local_deletion(deletion):
    async def after_remote(*_):
        deletion.provider.delete_voice.assert_awaited_once_with("remote-fixture")
        return True

    deletion.repo.delete.side_effect = after_remote
    result = await deletion.svc.delete(deletion.user_id, deletion.voice_id)

    assert result.ok and result.remote_deleted
    deletion.catalog.lock_for_speech.assert_awaited_once()
    deletion.catalog.resolve_speech_model.assert_awaited_once_with(
        deletion.user_id, "protected-voice-model", "tts", require_enabled=False,
    )
    deletion.repo.delete.assert_awaited_once_with(deletion.user_id, deletion.voice_id)
    deletion.session.commit.assert_awaited_once()


@pytest.mark.asyncio
@pytest.mark.parametrize("failure", ["missing_credentials", "provider_error"])
async def test_delete_failure_preserves_local_record_and_reports_unconfirmed_remote(deletion, failure):
    if failure == "missing_credentials":
        deletion.catalog.resolve_speech_model.side_effect = ApplicationError(
            "Credentials missing", status_code=503, code="SPEECH_MODEL_UNAVAILABLE",
        )
    else:
        deletion.provider.delete_voice.side_effect = SpeechProviderError("Provider timed out")

    with pytest.raises(ApplicationError) as raised:
        await deletion.svc.delete(deletion.user_id, deletion.voice_id)

    assert raised.value.status_code == 502
    assert raised.value.code == "VOICE_REMOTE_DELETE_FAILED"
    deletion.repo.delete.assert_not_awaited()
    deletion.session.commit.assert_not_awaited()

    result = await deletion.svc.delete(deletion.user_id, deletion.voice_id, local_only=True)
    assert result.ok and not result.remote_deleted
    deletion.catalog.resolve_speech_model.assert_awaited_once()
    deletion.repo.delete.assert_awaited_once_with(deletion.user_id, deletion.voice_id)
    deletion.session.commit.assert_awaited_once()


@pytest.mark.asyncio
@pytest.mark.parametrize("local_only", [False, True])
async def test_delete_requires_an_owned_voice_before_touching_provider(deletion, local_only):
    deletion.repo.get_owned.return_value = None
    deletion.repo.delete.return_value = False

    with pytest.raises(NotFoundError) as raised:
        await deletion.svc.delete(deletion.user_id, deletion.voice_id, local_only=local_only)

    assert raised.value.code == "VOICE_NOT_FOUND"
    deletion.catalog.resolve_speech_model.assert_not_awaited()
    deletion.provider.delete_voice.assert_not_awaited()
    deletion.session.commit.assert_not_awaited()
