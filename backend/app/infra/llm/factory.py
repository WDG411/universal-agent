# 负责创建各提供商的对话、向量和重排客户端。注册表提供声明规格，工厂负责 SDK 参数差异。

from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from typing import Any

from langchain.chat_models import init_chat_model
from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel
from langchain_ollama import OllamaEmbeddings
from langchain_openai import OpenAIEmbeddings

from .rerank import DashScopeReranker


@dataclass(frozen=True, slots=True)
class ProviderSpec:
    """单个模型厂商的连接声明（来自 config/models.yaml 的 providers 节点）"""

    name: str
    model_provider: str
    api_key_env: str = ""
    base_url_env: str = ""


@dataclass(frozen=True, slots=True)
class ModelSpec:
    """单个对话模型的声明式规格（来自 config/models.yaml 的 models 节点）"""

    name: str
    provider: str
    temperature: float | None = None
    max_tokens: int | None = None
    disable_thinking: bool = False
    fallback_model: str | None = None
    extra_kwargs: dict[str, Any] = field(default_factory=dict)


@dataclass(frozen=True, slots=True)
class EmbeddingSpec:
    """向量模型声明式规格（来自 config/models.yaml 的 embeddings 节点）"""

    name: str
    provider: str
    dimensions: int = 1024


@dataclass(frozen=True, slots=True)
class RerankSpec:
    """重排模型声明式规格（来自 config/models.yaml 的 rerankers 节点）"""

    name: str
    provider: str


ProviderAdapter = Callable[[ModelSpec, dict[str, Any]], dict[str, Any]]


# 把通用配置转换为 Ollama 接受的思考与输出长度参数。
def _adapt_ollama_kwargs(spec: ModelSpec, kwargs: dict[str, Any]) -> dict[str, Any]:
    """Ollama 适配策略：映射 num_predict 与 reasoning 参数"""
    if spec.max_tokens is not None:
        kwargs["num_predict"] = spec.max_tokens
    if spec.disable_thinking:
        kwargs["reasoning"] = False
    return kwargs


# 按 OpenAI 兼容客户端的参数形状保留配置及提供商扩展。
def _adapt_openai_compatible_kwargs(spec: ModelSpec, kwargs: dict[str, Any]) -> dict[str, Any]:
    """DeepSeek / OpenAI 兼容厂商适配策略：映射 max_tokens 与 extra_body"""
    if spec.max_tokens is not None:
        kwargs["max_tokens"] = spec.max_tokens
    if spec.disable_thinking:
        extra_body = dict(kwargs.get("extra_body") or {})
        extra_body.setdefault("thinking", {"type": "disabled"})
        kwargs["extra_body"] = extra_body
    return kwargs


_PROVIDER_ADAPTERS: dict[str, ProviderAdapter] = {
    "ollama": _adapt_ollama_kwargs,
    "deepseek": _adapt_openai_compatible_kwargs,
    "openai": _adapt_openai_compatible_kwargs,
}


class ModelFactory:
    """无状态模型工厂：根据声明式规格 + 环境变量构造 Chat / Embedding / Reranker"""

    # 从合并环境中查找规格引用的地址和凭证，模型配置文件只存这些变量名。
    @staticmethod
    def _resolve_auth(
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> tuple[str, str]:
        api_key = env.get(provider_spec.api_key_env, "").strip() if provider_spec.api_key_env else ""
        base_url = env.get(provider_spec.base_url_env, "").strip() if provider_spec.base_url_env else ""
        return api_key, base_url

    # 将提供商默认值和模型覆盖组合成适当的聊天客户端。
    @classmethod
    def create(
        cls,
        spec: ModelSpec,
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> BaseChatModel:
        kwargs: dict[str, Any] = {
            "model": spec.name,
            "model_provider": provider_spec.model_provider,
            **spec.extra_kwargs,
        }
        if spec.temperature is not None:
            kwargs["temperature"] = spec.temperature

        api_key, base_url = cls._resolve_auth(provider_spec, env)
        if base_url:
            kwargs["base_url"] = base_url
        if api_key:
            kwargs["api_key"] = api_key

        adapter = _PROVIDER_ADAPTERS.get(provider_spec.model_provider)
        if adapter is not None:
            kwargs = adapter(spec, kwargs)
        elif spec.max_tokens is not None:
            kwargs["max_tokens"] = spec.max_tokens

        return init_chat_model(**kwargs)

    # 按提供商实现选择向量客户端并传递声明中的向量维度。
    @classmethod
    def create_embedding(
        cls,
        spec: EmbeddingSpec,
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> Embeddings:
        api_key, base_url = cls._resolve_auth(provider_spec, env)
        if provider_spec.model_provider == "ollama":
            kwargs: dict[str, Any] = {
                "model": spec.name,
                "dimensions": spec.dimensions,
            }
            if base_url:
                kwargs["base_url"] = base_url
            return OllamaEmbeddings(**kwargs)

        if provider_spec.model_provider == "openai":
            kwargs = {
                "model": spec.name,
                "dimensions": spec.dimensions,
                # 必须关闭本地 tiktoken 预分词（百炼等 OpenAI 兼容 Embeddings 仅接受字符串数组）
                "check_embedding_ctx_length": False,
                "chunk_size": 10,
            }
            if api_key:
                kwargs["api_key"] = api_key
            if base_url:
                kwargs["base_url"] = base_url
            return OpenAIEmbeddings(**kwargs)

        raise ValueError(f"暂不支持为厂商 '{provider_spec.model_provider}' 创建 Embedding 模型")

    # 创建需要单独 HTTP 调用的排序适配器。
    @classmethod
    def create_reranker(
        cls,
        spec: RerankSpec,
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> DashScopeReranker:
        api_key, base_url = cls._resolve_auth(provider_spec, env)
        return DashScopeReranker(
            model_name=spec.name,
            api_key=api_key,
            base_url=base_url or "https://dashscope.aliyuncs.com/compatible-mode/v1",
        )
