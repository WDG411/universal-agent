# 负责创建各平台的对话、向量和重排客户端。注册表提供声明规格，工厂统一委派给平台策略对象。

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass, field
from typing import Any

from langchain.chat_models import init_chat_model
from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel

from .rerank import DashScopeReranker
from .strategies import get_provider_strategy


@dataclass(frozen=True, slots=True)
class ProviderSpec:
    """单个模型厂商的连接声明（由适配层声明）。"""

    name: str
    model_provider: str
    api_key_env: str = ""
    base_url_env: str = ""
    # 环境变量可覆盖官方端点。默认地址确保凭证交给正确的提供商。
    default_base_url: str = ""
    # 自定义连接在目录刷新时解析。密钥不进入对象 repr 或结构化日志。
    base_url: str = ""
    api_key: str = field(default="", repr=False)


@dataclass(frozen=True, slots=True)
class ModelSpec:
    """单个对话模型的声明式规格（来自模型目录）。"""

    name: str
    provider: str
    temperature: float | None = None
    max_tokens: int | None = None
    disable_thinking: bool = False
    fallback_model: str | None = None
    extra_kwargs: dict[str, Any] = field(default_factory=dict)
    upstream_name: str = ""


@dataclass(frozen=True, slots=True)
class EmbeddingSpec:
    """向量模型声明式规格（来自模型目录）。"""

    name: str
    provider: str
    dimensions: int = 1024
    # 模型行的独立身份参与物理向量集合的命名。
    index_key: str = ""
    upstream_name: str = ""


@dataclass(frozen=True, slots=True)
class RerankSpec:
    """重排模型声明式规格（来自模型目录）。"""

    name: str
    provider: str
    upstream_name: str = ""


class ModelFactory:
    """无状态模型工厂：解析凭证并按平台策略构造 Chat / Embedding / Reranker 客户端。"""

    @staticmethod
    def resolve_auth(
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> tuple[str, str]:
        api_key = env.get(provider_spec.api_key_env, "").strip() if provider_spec.api_key_env else ""
        base_url = env.get(provider_spec.base_url_env, "").strip() if provider_spec.base_url_env else ""
        return provider_spec.api_key or api_key, provider_spec.base_url or base_url or provider_spec.default_base_url

    @classmethod
    def create(
        cls,
        spec: ModelSpec,
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> BaseChatModel:
        api_key, base_url = cls.resolve_auth(provider_spec, env)
        strategy = get_provider_strategy(provider_spec.model_provider)
        kwargs = strategy.build_chat_kwargs(spec, api_key=api_key, base_url=base_url)
        return init_chat_model(**kwargs)

    @classmethod
    def create_embedding(
        cls,
        spec: EmbeddingSpec,
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> Embeddings:
        api_key, base_url = cls.resolve_auth(provider_spec, env)
        strategy = get_provider_strategy(provider_spec.model_provider)
        return strategy.create_embedding(spec, api_key=api_key, base_url=base_url)

    @classmethod
    def create_reranker(
        cls,
        spec: RerankSpec,
        provider_spec: ProviderSpec,
        env: Mapping[str, str],
    ) -> DashScopeReranker:
        api_key, base_url = cls.resolve_auth(provider_spec, env)
        strategy = get_provider_strategy(provider_spec.model_provider)
        return strategy.create_reranker(spec, api_key=api_key, base_url=base_url)
