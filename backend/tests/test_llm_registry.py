# 验证模型配置到实际客户端的装配过程。测试注入替身工厂和临时 YAML，避免请求外部模型。

from pathlib import Path
from typing import Any
from unittest.mock import MagicMock, patch

from langchain_core.runnables import RunnableLambda
import pytest

from app.infra.llm import (
    ModelFactory,
    ModelNotFoundError,
    ModelRegistry,
    ModelSpec,
    ProviderSpec,
    get_chat_model,
    get_role_model,
)


# 读取配置时解析环境变量引用。缺少必需凭证的提供商模型应被过滤。
def test_registry_loads_yaml_with_env_secrets_and_skips_unconfigured_keys(tmp_path: Path):
    """验证 YAML + .env 协作：有 Key 的厂商自动激活，无 Key 的厂商自动跳过"""
    yaml_file = tmp_path / "models.yaml"
    yaml_file.write_text(
        """
providers:
  ollama:
    model_provider: ollama
    base_url_env: OLLAMA_BASE_URL
  deepseek:
    model_provider: deepseek
    api_key_env: DEEPSEEK_API_KEY
  dashscope:
    model_provider: openai
    api_key_env: DASHSCOPE_API_KEY
    base_url_env: DASHSCOPE_BASE_URL
models:
  qwen3.5:4b:
    provider: ollama
  deepseek-chat:
    provider: deepseek
  qwen-plus:
    provider: dashscope
roles:
  default_chat: qwen3.5:4b
  router: qwen3.5:4b
""".strip(),
        encoding="utf-8",
    )

    env_only_ollama = {
        "OLLAMA_BASE_URL": "http://127.0.0.1:11434",
        "DEEPSEEK_API_KEY": "",
        "DASHSCOPE_API_KEY": "",
    }
    reg_local = ModelRegistry.from_yaml(yaml_file, env=env_only_ollama)
    assert reg_local.list_models() == ["qwen3.5:4b"]
    assert reg_local.resolve_role("default_chat") == "qwen3.5:4b"
    assert reg_local.resolve_role("router") == "qwen3.5:4b"

    # 一旦 .env 补齐了 DEEPSEEK_API_KEY 与 DASHSCOPE_API_KEY，对应模型自动激活进 Map
    env_all = {
        "OLLAMA_BASE_URL": "http://127.0.0.1:11434",
        "DEEPSEEK_API_KEY": "sk-deepseek-demo",
        "DASHSCOPE_API_KEY": "sk-dashscope-demo",
        "DASHSCOPE_BASE_URL": "https://dashscope.aliyuncs.com/compatible-mode/v1",
    }
    reg_all = ModelRegistry.from_yaml(yaml_file, env=env_all)
    assert set(reg_all.list_models()) == {"qwen3.5:4b", "deepseek-chat", "qwen-plus"}


# 检查同一声明在不同 SDK 的参数名称和嵌套位置都正确。
def test_factory_strategy_adapts_thinking_and_max_tokens_per_provider():
    """验证 ModelFactory 的厂商策略：Ollama 映射 reasoning/num_predict，DeepSeek 映射 extra_body/max_tokens"""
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

    assert captured[0]["model_provider"] == "ollama"
    assert captured[0]["num_predict"] == 512
    assert captured[0]["reasoning"] is False
    assert "temperature" not in captured[0]
    assert "extra_body" not in captured[0]

    assert captured[1]["model_provider"] == "deepseek"
    assert captured[1]["max_tokens"] == 1024
    assert captured[1]["extra_body"] == {"thinking": {"type": "disabled"}}
    assert "temperature" not in captured[1]
    assert captured[1]["api_key"] == "sk-ds"


# 未知模型报稳定错误，避免退回不透明的默认值。
def test_registry_unknown_model_raises_404():
    reg = ModelRegistry(env={})
    with pytest.raises(ModelNotFoundError) as exc_info:
        reg.ensure_exists("ghost-model")
    assert exc_info.value.status_code == 404
    assert exc_info.value.code == "MODEL_NOT_FOUND"


# 覆盖按模型名复用客户端、职责解析与可选回退组合。
def test_registry_caches_by_model_name_and_resolves_roles_with_fallback_and_nostream(tmp_path: Path):
    """验证 Map 以模型名为 key 缓存实例，职能查询走同一张 Map，且 tools 在 with_fallbacks 前绑定"""
    yaml_file = tmp_path / "models.yaml"
    yaml_file.write_text(
        """
providers:
  ollama:
    model_provider: ollama
    base_url_env: OLLAMA_BASE_URL
models:
  primary-model:
    provider: ollama
    fallback_model: backup-model
  backup-model:
    provider: ollama
roles:
  default_chat: primary-model
  router: backup-model
""".strip(),
        encoding="utf-8",
    )

    reg = ModelRegistry.from_yaml(yaml_file, env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"})
    bound_calls: list[str] = []

    def fake_init_chat_model(**kwargs: Any):
        model_name = kwargs["model"]
        runnable = RunnableLambda(lambda x: f"{model_name}:{x}")
        mock_model = MagicMock()
        mock_model.bind_tools.side_effect = lambda tools: (bound_calls.append(model_name), runnable)[1]
        return mock_model

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model) as mock_init:
        first = reg.get_by_role("default_chat", tools=[object()], disable_streaming=True)
        # 再次按模型名直接取，应命中 Map 缓存不重复构造
        reg.get("primary-model", tools=[object()])
        # 按 router 职能取 backup-model，也复用同一份缓存实例
        reg.get_by_role("router")

    assert mock_init.call_count == 2
    assert bound_calls == ["primary-model", "backup-model", "primary-model", "backup-model"]
    assert "nostream" in (first.config.get("tags") or [])


# 对齐启动预热语义，业务运行必须明确调用角色或模型。
def test_eager_warmup_instantiates_all_models_and_forbids_implicit_default(tmp_path: Path):
    """验证启动期 eager=True 立即实例化所有可用模型，且禁止空参调用 get_chat_model / get_role_model"""
    yaml_file = tmp_path / "models.yaml"
    yaml_file.write_text(
        """
providers:
  ollama:
    model_provider: ollama
    base_url_env: OLLAMA_BASE_URL
models:
  m1:
    provider: ollama
  m2:
    provider: ollama
roles:
  default_chat: m1
  router: m2
""".strip(),
        encoding="utf-8",
    )

    instantiated: list[str] = []

    def fake_init_chat_model(**kwargs: Any):
        instantiated.append(kwargs["model"])
        return MagicMock()

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model):
        reg = ModelRegistry.from_yaml(
            yaml_file,
            env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"},
            eager=True,
        )

    assert instantiated == ["m1", "m2"]
    assert reg.list_roles() == {"default_chat": "m1", "router": "m2"}

    with pytest.raises(TypeError):
        get_chat_model()  # type: ignore[call-arg]
    with pytest.raises(ValueError):
        get_chat_model("   ")
    with pytest.raises(ValueError):
        get_role_model("")

