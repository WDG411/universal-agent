from unittest.mock import AsyncMock, Mock
from uuid import uuid4

import pytest

from app.core.config import settings
from app.core.crypto import encrypt_key
from app.core.exceptions import ApplicationError, ConflictError
from app.modules.auth.models import User
from app.modules.models import service, speech_service
from app.modules.models.bailian_catalog import SPEECH_PRESETS
from app.modules.models.models import ModelEntry, ModelPlatform
from app.modules.models.schemas import ModelKey, ModelUpdate, PlatformDelete, PlatformKey, PlatformUpdate


@pytest.fixture(autouse=True)
def _encryption_secret(monkeypatch):
    monkeypatch.setattr(settings.jwt, "secret_key", "test-unified-app-secret-32bytes-len")


def test_speech_models_stay_out_of_llm_catalog(monkeypatch):
    monkeypatch.setattr(service, "load_merged_env", lambda: {"DASHSCOPE_API_KEY": "fixture-key"})
    platform = ModelPlatform(id=uuid4(), user_id=2, provider="dashscope")

    platform.api_key_ciphertext = encrypt_key("fixture-key")

    def entry(kind: str, upstream_name: str) -> ModelEntry:
        return ModelEntry(
            id=upstream_name, catalog_id=uuid4(), platform_id=platform.id, kind=kind,
            upstream_name=upstream_name, enabled=True, disable_thinking=False,
        )

    registry = service._build_registry([
        entry("chat", "qwen-plus"),
        entry("asr", "paraformer-realtime-v2"),
        entry("tts", "cosyvoice-v3.5-flash"),
    ], [], [platform])

    assert registry.list_models() == ["qwen-plus"]
    assert not registry.list_embeddings()
    assert not registry.list_rerankers()


@pytest.mark.asyncio
async def test_bailian_import_skips_existing_and_can_be_repeated():
    platform = ModelPlatform(id=uuid4(), user_id=2, provider="dashscope")
    session = Mock()
    session.get = AsyncMock(return_value=platform)
    session.rollback = AsyncMock()
    catalog = service.ModelCatalogService(session)
    catalog.repo.revision = AsyncMock()
    existing = {"paraformer-realtime-v2", "cosyvoice-v3.5-flash"}
    catalog.repo.platform_model_names = AsyncMock(side_effect=lambda _: existing)
    catalog.repo.platform_models = AsyncMock(return_value=[])
    catalog._finish_edit = AsyncMock()
    catalog.bailian._finish_edit = catalog._finish_edit
    actor = User(id=2)

    response = await catalog.import_bailian(actor, PlatformKey(id=platform.id), speech_only=True)
    inserted = session.add_all.call_args.args[0]
    assert response.added_models == len(inserted) == len(SPEECH_PRESETS) - len(existing)
    keys = {(model.kind, model.upstream_name) for model in inserted}
    assert len(keys) == len(inserted)
    assert {name for _, name in keys}.isdisjoint(existing)
    assert all(model.enabled and model.platform_id == platform.id for model in inserted)
    assert all(model.quota_total is not None and model.quota_used == 0 for model in inserted)
    assert ("tts", "sambert-zhichu-v1") in keys
    assert ("asr", "qwen3-asr-flash") in keys

    existing.update(name for _, name in keys)
    response = await catalog.import_bailian(actor, PlatformKey(id=platform.id), speech_only=True)
    assert response.added_models == 0
    session.add_all.assert_called_once()
    catalog._finish_edit.assert_awaited_once()
    session.rollback.assert_awaited_once()


@pytest.mark.asyncio
async def test_resolving_speech_model_respects_dashscope_platform_credentials(monkeypatch):
    env = {"DASHSCOPE_API_KEY": "fixture-default-key", "DASHSCOPE_BASE_URL": "https://default.test/compatible-mode/v1"}
    monkeypatch.setattr(speech_service, "load_merged_env", lambda: env)
    platform = ModelPlatform(id=uuid4(), user_id=2, provider="dashscope")
    model = ModelEntry(id="speech", display_name="Speech", upstream_name="cosyvoice-v3.5-flash")
    catalog = service.ModelCatalogService(AsyncMock())
    catalog.repo.speech_models = AsyncMock(return_value=[(model, platform)])
    catalog.repo.revision = AsyncMock()

    with pytest.raises(ApplicationError, match="语音模型平台缺少可用的凭证"):
        await catalog.resolve_speech_model(2, "speech", "tts")
    platform.api_key_ciphertext = encrypt_key("fixture-personal-key")
    connection = await catalog.resolve_speech_model(2, "speech", "tts", lock_catalog=True)
    assert connection.base_url == env["DASHSCOPE_BASE_URL"]
    assert connection.api_key == "fixture-personal-key"
    assert connection.api_key not in repr(connection)
    catalog.repo.revision.assert_awaited_once_with(2)

    platform.api_key_ciphertext = None
    platform.base_url = "https://workspace.test/compatible-mode/v1"
    assert await catalog.list_speech_models(2, "tts") == []
    with pytest.raises(ApplicationError, match="语音模型平台缺少可用的凭证"):
        await catalog.resolve_speech_model(2, "speech", "tts")

    platform.api_key_ciphertext = encrypt_key("fixture-workspace-key")
    connection = await catalog.resolve_speech_model(2, "speech", "tts", require_enabled=False)
    assert connection.base_url == platform.base_url
    assert connection.api_key == "fixture-workspace-key"
    assert catalog.repo.speech_models.await_args.kwargs["require_enabled"] is False


@pytest.fixture
def bound_catalog():
    platform = ModelPlatform(id=uuid4(), user_id=2, provider="dashscope")
    model = ModelEntry(
        id="referenced-tts",
        display_name="Fixture TTS",
        upstream_name="cosyvoice-v3.5-flash",
        kind="tts",
        platform_id=platform.id,
        enabled=True,
    )
    catalog = service.ModelCatalogService(AsyncMock())
    catalog.repo.revision = AsyncMock()
    catalog._get = AsyncMock(return_value=model)
    catalog._get_platform = AsyncMock(return_value=platform)
    catalog.speech._get_model = catalog._get
    catalog._check_unused = AsyncMock()
    catalog._finish_edit = AsyncMock()
    catalog.session.scalars.return_value = [model]
    return catalog, model, platform


@pytest.mark.asyncio
@pytest.mark.parametrize("operation", ["delete", "model_update", "platform_update", "platform_delete"])
async def test_voice_reference_blocks_catalog_change(bound_catalog, monkeypatch, operation):
    catalog, model, platform = bound_catalog
    actor = User(id=2)

    async def referenced(session, user_id, model_ids):
        assert session is catalog.session
        assert user_id == actor.id
        assert tuple(model_ids) == (model.id,)
        catalog.repo.revision.assert_awaited_once_with(2, writable=True)
        return [model.id]

    monkeypatch.setattr(service, "voice_profile_models", referenced)
    with pytest.raises(ConflictError) as raised:
        if operation == "delete":
            await catalog.delete(actor, ModelKey(id=model.id))
        elif operation == "model_update":
            await catalog.update(actor, ModelUpdate(
                id=model.id, display_name=model.display_name, upstream_name="cosyvoice-v3.5-plus",
                platform_id=platform.id, kind="tts",
            ))
        elif operation == "platform_delete":
            await catalog.delete_platform(actor, PlatformDelete(id=platform.id, model_ids=[model.id]))
        else:
            await catalog.update_platform(actor, PlatformUpdate(
                id=platform.id, name="Fixture platform", provider="dashscope",
                base_url="https://changed.test/compatible-mode/v1", api_key="fixture-key",
            ))

    assert raised.value.code == "MODEL_IN_USE"
    assert raised.value.detail == {"dependency": "voice_profiles", "model_ids": [model.id]}
    catalog.session.execute.assert_not_awaited()
    catalog._finish_edit.assert_not_awaited()


@pytest.mark.asyncio
@pytest.mark.parametrize("operation", ["delete", "platform_delete"])
async def test_force_delete_cleans_references_and_completes(bound_catalog, monkeypatch, operation):
    catalog, model, platform = bound_catalog
    actor = User(id=2)
    catalog.repo.clear_model_references = AsyncMock()
    catalog.repo.delete_platform_models = AsyncMock()
    clear_voice = AsyncMock(return_value=1)
    monkeypatch.setattr(service, "clear_local_voice_profiles", clear_voice)
    monkeypatch.setattr(service, "cache_delete", AsyncMock())

    if operation == "delete":
        await catalog.delete(actor, ModelKey(id=model.id, force=True))
        catalog.repo.clear_model_references.assert_awaited_once_with((model.id,), actor.id)
        catalog.session.delete.assert_awaited_once_with(model)
    else:
        await catalog.delete_platform(actor, PlatformDelete(id=platform.id, model_ids=[model.id], force=True))
        catalog.repo.clear_model_references.assert_awaited_once_with({model.id}, actor.id)
        catalog.repo.delete_platform_models.assert_awaited_once_with(platform.id, actor.id, {model.id})
        catalog.session.delete.assert_awaited_once_with(platform)

    clear_voice.assert_awaited_once_with(catalog.session, actor.id, model.id)
    catalog._check_unused.assert_not_awaited()
    catalog._finish_edit.assert_awaited_once()


@pytest.mark.asyncio
async def test_owner_recovery_clears_only_the_named_tts_model_under_write_lock(bound_catalog, monkeypatch):
    catalog, model, _ = bound_catalog
    owner = User(id=2)
    request = ModelKey(id=model.id)

    async def clear(session, user_id, model_id):
        assert session is catalog.session
        assert user_id == owner.id
        assert model_id == model.id
        catalog.repo.revision.assert_awaited_once_with(2, writable=True)
        return 3

    monkeypatch.setattr(speech_service, "clear_local_voice_profiles", clear)
    result = await catalog.clear_local_voice_profiles(owner, request)
    assert result.ok and result.removed_voice_profiles == 3
    catalog.session.commit.assert_awaited_once()

    model.kind = "asr"
    with pytest.raises(ApplicationError) as raised:
        await catalog.clear_local_voice_profiles(owner, request)
    assert raised.value.code == "INVALID_SPEECH_MODEL"
