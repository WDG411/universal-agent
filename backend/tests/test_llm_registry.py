# 验证模型配置到实际客户端的装配过程。测试注入替身工厂和内存配置，避免请求外部模型。

from typing import Any
from unittest.mock import MagicMock, patch

from langchain_core.runnables import RunnableLambda
import pytest

from app.infra.llm import (
    DashScopeReranker,
    EmbeddingSpec,
    ModelFactory,
    ModelNotFoundError,
    ModelRegistry,
    ModelSpec,
    ProviderSpec,
    RerankSpec,
    get_chat_model,
    get_role_model,
)


def test_registry_loads_configuration_with_env_secrets_and_skips_unconfigured_keys():
    """验证模型配置与服务端环境协作：有 Key 的厂商自动激活，无 Key 的厂商自动跳过"""
    configuration = {
        "providers": {
            "ollama": {"model_provider": "ollama", "base_url_env": "OLLAMA_BASE_URL"},
            "deepseek": {"model_provider": "deepseek", "api_key_env": "DEEPSEEK_API_KEY"},
            "dashscope": {
                "model_provider": "dashscope",
                "api_key_env": "DASHSCOPE_API_KEY",
                "base_url_env": "DASHSCOPE_BASE_URL",
            },
        },
        "models": {
            "qwen3.5:4b": {"provider": "ollama"},
            "deepseek-chat": {"provider": "deepseek"},
            "qwen-plus": {"provider": "dashscope"},
        },
        "roles": {"normal": "qwen3.5:4b", "router": "qwen3.5:4b"},
    }

    env_only_ollama = {
        "OLLAMA_BASE_URL": "http://127.0.0.1:11434",
        "DEEPSEEK_API_KEY": "",
        "DASHSCOPE_API_KEY": "",
    }
    reg_local = ModelRegistry(env=env_only_ollama).load_config(configuration)
    assert reg_local.list_models() == ["qwen3.5:4b"]
    assert reg_local.resolve_role("normal") == "qwen3.5:4b"
    assert reg_local.resolve_role("router") == "qwen3.5:4b"

    env_all = {
        "OLLAMA_BASE_URL": "http://127.0.0.1:11434",
        "DEEPSEEK_API_KEY": "sk-deepseek-demo",
        "DASHSCOPE_API_KEY": "sk-dashscope-demo",
        "DASHSCOPE_BASE_URL": "https://dashscope.aliyuncs.com/compatible-mode/v1",
    }
    reg_all = ModelRegistry(env=env_all).load_config(configuration)
    assert set(reg_all.list_models()) == {"qwen3.5:4b", "deepseek-chat", "qwen-plus"}


def test_factory_strategy_adapts_thinking_and_max_tokens_per_provider():
    """验证四大平台独立策略：Ollama、DashScope、DeepSeek、OpenAI 各自映射思考开关与鉴权参数"""
    captured: list[dict[str, Any]] = []

    def fake_init_chat_model(**kwargs: Any):
        captured.append(kwargs)
        return MagicMock()

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model):
        ModelFactory.create(
            ModelSpec(name="qwen3.5:4b", provider="ollama", max_tokens=512, disable_thinking=True),
            ProviderSpec(name="ollama", model_provider="ollama", base_url_env="OLLAMA_BASE_URL"),
            {"OLLAMA_BASE_URL": "http://127.0.0.1:11434"},
        )
        ModelFactory.create(
            ModelSpec(name="deepseek-chat", provider="deepseek", max_tokens=1024, disable_thinking=True),
            ProviderSpec(name="deepseek", model_provider="deepseek", api_key_env="DEEPSEEK_API_KEY"),
            {"DEEPSEEK_API_KEY": "sk-ds"},
        )
        ModelFactory.create(
            ModelSpec(name="qwen4-max", provider="dashscope", max_tokens=2048, disable_thinking=True),
            ProviderSpec(
                name="dashscope",
                model_provider="dashscope",
                api_key_env="DASHSCOPE_API_KEY",
                default_base_url="https://dashscope.aliyuncs.com/compatible-mode/v1",
            ),
            {"DASHSCOPE_API_KEY": "sk-bailian"},
        )
        ModelFactory.create(
            ModelSpec(name="gpt-4o", provider="openai", max_tokens=4096, disable_thinking=True),
            ProviderSpec(
                name="openai",
                model_provider="openai",
                api_key_env="OPENAI_API_KEY",
                default_base_url="https://api.openai.com/v1",
            ),
            {"OPENAI_API_KEY": "sk-openai"},
        )

    assert captured[0]["model_provider"] == "ollama"
    assert captured[0]["num_predict"] == 512
    assert captured[0]["reasoning"] is False
    assert "temperature" not in captured[0]
    assert "extra_body" not in captured[0]

    assert captured[1]["model_provider"] in ("deepseek", "openai")
    assert captured[1]["max_tokens"] == 1024
    assert captured[1]["extra_body"] == {"thinking": {"type": "disabled"}}
    assert captured[1]["api_key"] == "sk-ds"

    assert captured[2]["model_provider"] == "openai"
    assert captured[2]["max_tokens"] == 2048
    assert captured[2]["extra_body"] == {"enable_thinking": False}
    assert captured[2]["api_key"] == "sk-bailian"
    assert captured[2]["base_url"] == "https://dashscope.aliyuncs.com/compatible-mode/v1"

    assert captured[3]["model_provider"] == "openai"
    assert captured[3]["max_tokens"] == 4096
    assert captured[3]["extra_body"] == {"thinking": {"type": "disabled"}}
    assert captured[3]["api_key"] == "sk-openai"


def test_factory_strategy_embedding_and_rerank_capabilities():
    """验证各平台策略对向量与重排的能力边界控制"""
    dashscope_spec = ProviderSpec(
        name="dashscope",
        model_provider="dashscope",
        api_key="sk-bailian",
        default_base_url="https://dashscope.aliyuncs.com/compatible-mode/v1",
    )
    reranker = ModelFactory.create_reranker(
        RerankSpec(name="qwen3-rerank", provider="dashscope"),
        dashscope_spec,
        {},
    )
    assert isinstance(reranker, DashScopeReranker)

    deepseek_spec = ProviderSpec(name="deepseek", model_provider="deepseek", api_key="sk-ds")
    with pytest.raises(ValueError, match="deepseek"):
        ModelFactory.create_embedding(
            EmbeddingSpec(name="embed", provider="deepseek", dimensions=1024),
            deepseek_spec,
            {},
        )
    with pytest.raises(ValueError, match="deepseek"):
        ModelFactory.create_reranker(RerankSpec(name="rerank", provider="deepseek"), deepseek_spec, {})

    openai_spec = ProviderSpec(name="openai", model_provider="openai", api_key="sk-openai")
    with pytest.raises(ValueError, match="openai"):
        ModelFactory.create_reranker(RerankSpec(name="rerank", provider="openai"), openai_spec, {})


def test_registry_unknown_model_raises_404():
    reg = ModelRegistry(env={})
    with pytest.raises(ModelNotFoundError) as exc_info:
        reg.ensure_exists("ghost-model")
    assert exc_info.value.status_code == 404
    assert exc_info.value.code == "MODEL_NOT_FOUND"


def test_registry_caches_by_model_name_and_resolves_roles_with_fallback_and_nostream():
    """验证 Map 以模型名为 key 缓存实例，职能查询走同一张 Map，且 tools 在 with_fallbacks 前绑定"""
    configuration = {
        "providers": {"ollama": {"model_provider": "ollama", "base_url_env": "OLLAMA_BASE_URL"}},
        "models": {
            "primary-model": {"provider": "ollama", "fallback_model": "backup-model"},
            "backup-model": {"provider": "ollama"},
        },
        "roles": {"normal": "primary-model", "router": "backup-model"},
    }

    reg = ModelRegistry(env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"}).load_config(configuration)
    bound_calls: list[str] = []

    def fake_init_chat_model(**kwargs: Any):
        model_name = kwargs["model"]
        runnable = RunnableLambda(lambda x: f"{model_name}:{x}")
        mock_model = MagicMock()
        mock_model.model_copy.return_value = mock_model
        mock_model.bind_tools.side_effect = lambda tools: (bound_calls.append(model_name), runnable)[1]
        return mock_model

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model) as mock_init:
        first = reg.get_by_role("normal", tools=[object()], disable_streaming=True)
        reg.get("primary-model", tools=[object()])
        reg.get_by_role("router")

    assert mock_init.call_count == 2
    assert bound_calls == ["primary-model", "backup-model", "primary-model", "backup-model"]
    assert "nostream" in (first.config.get("tags") or [])


def test_eager_warmup_instantiates_all_models_and_forbids_implicit_default():
    """验证启动期 eager=True 立即实例化所有可用模型，且禁止空参调用 get_chat_model / get_role_model"""
    configuration = {
        "providers": {"ollama": {"model_provider": "ollama", "base_url_env": "OLLAMA_BASE_URL"}},
        "models": {"m1": {"provider": "ollama"}, "m2": {"provider": "ollama"}},
        "roles": {"normal": "m1", "router": "m2"},
    }

    instantiated: list[str] = []

    def fake_init_chat_model(**kwargs: Any):
        instantiated.append(kwargs["model"])
        return MagicMock()

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model):
        reg = ModelRegistry(env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"}).load_config(
            configuration, eager=True,
        )

    assert instantiated == ["m1", "m2"]
    assert reg.list_roles() == {"normal": "m1", "router": "m2"}

    with pytest.raises(TypeError):
        get_chat_model()  # type: ignore[call-arg]
    with pytest.raises(ValueError):
        get_chat_model("   ", user_id=1)
    with pytest.raises(ValueError):
        get_role_model("", user_id=1)
