from unittest.mock import AsyncMock, Mock
from uuid import uuid4

import httpx
import pytest
from pydantic import BaseModel

from app.core.config import settings
from app.infra.llm.registry import ModelRegistry
from app.modules.auth.models import User
from app.modules.models import service
from app.modules.models.bailian_client import (
    BailianCatalogClient,
    BailianRemoteModel,
    discover_bailian_presets,
)
from app.modules.models.credentials import encrypt_key
from app.modules.models.models import ModelPlatform
from app.modules.models.schemas import PlatformKey


@pytest.fixture(autouse=True)
def _secret(monkeypatch):
    monkeypatch.setattr(settings.model_credentials, "secret", "test-independent-encryption-secret")


def _remote(
    model: str,
    caps: tuple[str, ...],
    *,
    name: str | None = None,
    offline: str | None = None,
    inference_provider: str = "aliyun-bailian",
) -> BailianRemoteModel:
    return BailianRemoteModel(
        model=model,
        name=name or model,
        provider="qwen",
        inference_provider=inference_provider,
        capabilities=caps,
        features=(),
        context_window=131072,
        max_input_tokens=128000,
        max_output_tokens=8192,
        prices=(),
        equivalent_snapshot=None,
        offline_time=offline,
    )


def test_discover_bailian_presets_filters_third_party_async_and_non_compatible_models():
    models = [
        _remote("qwen3.8-max", ("TG", "Reasoning"), name="Qwen3.8-Max"),
        _remote("qwen3.8-max-0902", ("TG", "Reasoning")),  # redundant date snapshot
        _remote("qwen3.7-plus", ("TG",)),
        _remote("qwen3.7-plus-2026-05-26", ("TG",)),  # redundant date snapshot
        _remote("qwen-old-offline", ("TG",), offline="2026-01-01"),  # offline
        _remote("qwen-vl-ocr", ("TG", "VU")),  # specialized OCR excluded
        _remote("vanchin/deepseek-v4.1-flash", ("TG",), inference_provider="vanchin"),  # third-party marketplace
        _remote("ZHIPU/GLM-5.4", ("TG",), inference_provider="zhipu-ai"),  # third-party marketplace
        _remote("decision-model", ("TG",)),  # not exposed on compatible-mode/v1/models
        _remote("qwen3.7-text-embedding", ("TR",)),
        _remote("text-embedding-async-v2", ("TR",)),  # async batch-only embedding excluded
        _remote("qwen3.7-text-rerank", ("TR",)),
        _remote("qwen-audio-3.1-tts-flash", ("TTS", "Realtime-Text-to-Speech")),
        _remote("paraformer-realtime-v2", ("Realtime-ASR",)),
        _remote("unsupported-tts-model", ("TTS",)),
    ]

    all_discovered = discover_bailian_presets(
        models,
        authorized_ids=set(),
        compatible_chat_ids={"qwen3.8-max", "qwen3.7-plus", "vanchin/deepseek-v4.1-flash"},
    )
    by_name = {preset.upstream_name: (preset.kind, preset.dimensions, label) for preset, label in all_discovered}
    assert by_name == {
        "qwen3.8-max": ("chat", None, "Qwen3.8-Max"),
        "qwen3.7-plus": ("chat", None, "qwen3.7-plus"),
        "qwen3.7-text-embedding": ("embedding", 1024, "qwen3.7-text-embedding"),
        "qwen3.7-text-rerank": ("rerank", None, "qwen3.7-text-rerank"),
        "qwen-audio-3.1-tts-flash": ("tts", None, "qwen-audio-3.1-tts-flash"),
        "paraformer-realtime-v2": ("asr", None, "paraformer-realtime-v2"),
    }

    # Sub-workspace allowlist filters strictly to authorized IDs.
    scoped = discover_bailian_presets(models, authorized_ids={"qwen3.8-max", "qwen3.7-text-rerank"})
    assert [preset.upstream_name for preset, _ in scoped] == ["qwen3.8-max", "qwen3.7-text-rerank"]


@pytest.mark.asyncio
async def test_bailian_catalog_client_fetches_models_permissions_compatible_and_limits(monkeypatch):
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == "Bearer sk-live-test"
        path = request.url.path
        if path == "/api/v1/models":
            return httpx.Response(200, json={
                "success": True,
                "output": {
                    "total": 1,
                    "models": [{
                        "model": "qwen4-max",
                        "name": "Qwen4-Max",
                        "provider": "qwen",
                        "inference_provider": "aliyun-bailian",
                        "capabilities": ["TG", "Reasoning"],
                        "features": ["function-calling"],
                        "model_info": {"context_window": 1000000, "max_input_tokens": 900000, "max_output_tokens": 65536},
                        "prices": [{"range_name": "Default", "prices": [
                            {"type": "input_token", "price": "10", "price_unit": "每百万tokens", "price_name": "输入"},
                        ]}],
                    }],
                },
            })
        if path == "/api/v1/models/permissions":
            return httpx.Response(200, json={
                "success": True,
                "output": {"total": 1, "permissions": [{"model": "qwen4-max"}]},
            })
        if path == "/compatible-mode/v1/models":
            return httpx.Response(200, json={
                "object": "list",
                "data": [{"id": "qwen4-max", "object": "model"}],
            })
        if path == "/api/v1/models/limits":
            return httpx.Response(200, json={
                "success": True,
                "output": {
                    "total": 1,
                    "quotas": [{
                        "model": "qwen4-max",
                        "model_limit": {"request_limit": 180, "request_limit_period": 60, "usage_limit": 500000, "usage_limit_field": "total_tokens", "usage_limit_period": 6},
                        "workspace_limit": None,
                    }],
                },
            })
        return httpx.Response(404)

    real_client = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kwargs: real_client(transport=httpx.MockTransport(handler), **kwargs))

    client = BailianCatalogClient(
        base_url="https://ws-demo.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
        api_key="sk-live-test",
    )
    models = await client.fetch_models()
    authorized = await client.fetch_authorized_model_ids()
    compatible = await client.fetch_compatible_model_ids()
    limits = await client.fetch_limits()

    assert len(models) == 1 and models[0].model == "qwen4-max" and models[0].context_window == 1000000
    assert models[0].inference_provider == "aliyun-bailian"
    assert models[0].prices[0].price == "10"
    assert authorized == {"qwen4-max"}
    assert compatible == {"qwen4-max"}
    assert limits["qwen4-max"].usage_limit == 500000
    assert limits["qwen4-max"].request_limit == 180


@pytest.mark.asyncio
async def test_console_echoes_platform_api_key_for_owner():
    platform = ModelPlatform(
        id=uuid4(),
        user_id=2,
        name="百炼",
        provider="dashscope",
        base_url="https://ws-demo.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
        api_key_ciphertext=encrypt_key("sk-owner-secret-key"),
    )
    session = Mock()
    catalog = service.ModelCatalogService(session)
    catalog.repo.revision = AsyncMock()
    catalog.repo.platforms = AsyncMock(return_value=[platform])
    catalog.repo.models = AsyncMock(return_value=[])
    catalog.repo.roles = AsyncMock(return_value=[])

    console = await catalog.get_console(User(id=2, is_admin=False))
    assert len(console.platforms) == 1
    assert console.platforms[0].has_api_key is True
    assert console.platforms[0].api_key == "sk-owner-secret-key"


def test_registry_get_sets_disable_streaming_flag_on_model_copy():
    class DummyChatModel(BaseModel):
        disable_streaming: bool = False
        tags: list[str] = []

        def with_config(self, cfg):
            return self.model_copy(update={"tags": list(cfg.get("tags", []))})

    reg = ModelRegistry()
    original = DummyChatModel()
    reg.register_model("m1", original)  # type: ignore[arg-type]

    non_streaming = reg.get("m1", disable_streaming=True, with_fallback=False)
    assert original.disable_streaming is False
    assert non_streaming.disable_streaming is True
    assert "nostream" in non_streaming.tags
