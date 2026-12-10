# 提供商客户端构造策略与注册表（Strategy + Registry + Template Method 模式）。
# 四大平台（Ollama / DashScope / OpenAI / DeepSeek）各自对接对应的 langchain-* 官方包，
# 新增平台只需注册对应 Strategy 子类，无需修改 ModelFactory 核心代码（遵循开闭原则）。

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from importlib.util import find_spec
from typing import TYPE_CHECKING, Any

from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel
from langchain_ollama import OllamaEmbeddings
from langchain_openai import OpenAIEmbeddings

from app.core.outbound_guard import (
    SafeAsyncHTTPTransport,
    SafeSyncHTTPTransport,
    create_safe_async_client,
    create_safe_sync_client,
)

from .rerank import DashScopeReranker

if TYPE_CHECKING:
    from .factory import EmbeddingSpec, ModelSpec, RerankSpec


def _has_package(module_name: str) -> bool:
    """检测可选 LangChain 厂商驱动包是否已安装，便于离线单测环境安全降级。"""
    return find_spec(module_name) is not None


class ProviderStrategy(ABC):
    """单个模型平台的客户端构造策略基类。"""

    provider_name: str

    @property
    @abstractmethod
    def sdk_provider(self) -> str:
        """返回传给 LangChain init_chat_model 的底层驱动名。"""

    def build_chat_kwargs(
        self,
        spec: ModelSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> dict[str, Any]:
        """模板方法：组装公共对话参数，再交由各平台子类适配鉴权与特有参数。"""
        kwargs: dict[str, Any] = {
            "model": spec.upstream_name or spec.name,
            "model_provider": self.sdk_provider,
            **spec.extra_kwargs,
        }
        if spec.temperature is not None:
            kwargs["temperature"] = spec.temperature
        if base_url:
            kwargs["base_url"] = base_url
        if api_key:
            self._apply_auth(kwargs, api_key)
        self._apply_model_params(spec, kwargs)
        return kwargs

    def create_chat(
        self,
        spec: ModelSpec,
        *,
        api_key: str,
        base_url: str,
        init_fn: Callable[..., BaseChatModel],
    ) -> BaseChatModel:
        """默认通过 init_chat_model 构造对话客户端；拥有独立构造类的平台可重写。"""
        kwargs = self.build_chat_kwargs(spec, api_key=api_key, base_url=base_url)
        return init_fn(**kwargs)

    def _apply_auth(self, kwargs: dict[str, Any], api_key: str) -> None:
        kwargs["api_key"] = api_key

    def _apply_model_params(self, spec: ModelSpec, kwargs: dict[str, Any]) -> None:
        if spec.max_tokens is not None:
            kwargs["max_tokens"] = spec.max_tokens

    def create_embedding(
        self,
        spec: EmbeddingSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> Embeddings:
        raise ValueError(f"平台 '{self.provider_name}' 暂不支持向量模型")

    def create_reranker(
        self,
        spec: RerankSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> DashScopeReranker:
        raise ValueError(f"平台 '{self.provider_name}' 暂不支持重排模型")


class OllamaStrategy(ProviderStrategy):
    """本地 / 远程 Ollama 平台策略（langchain-ollama）。"""

    provider_name = "ollama"

    @property
    def sdk_provider(self) -> str:
        return "ollama"

    def _apply_auth(self, kwargs: dict[str, Any], api_key: str) -> None:
        kwargs["client_kwargs"] = {"headers": {"Authorization": f"Bearer {api_key}"}}

    def _apply_model_params(self, spec: ModelSpec, kwargs: dict[str, Any]) -> None:
        if spec.max_tokens is not None:
            kwargs["num_predict"] = spec.max_tokens
        if spec.disable_thinking:
            kwargs["reasoning"] = False
        kwargs.setdefault(
            "sync_client_kwargs",
            {"follow_redirects": False, "transport": SafeSyncHTTPTransport()},
        )
        kwargs.setdefault(
            "async_client_kwargs",
            {"follow_redirects": False, "transport": SafeAsyncHTTPTransport()},
        )

    def create_embedding(
        self,
        spec: EmbeddingSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> Embeddings:
        kwargs: dict[str, Any] = {
            "model": spec.upstream_name or spec.name,
            "dimensions": spec.dimensions,
            "sync_client_kwargs": {"follow_redirects": False, "transport": SafeSyncHTTPTransport()},
            "async_client_kwargs": {"follow_redirects": False, "transport": SafeAsyncHTTPTransport()},
        }
        if api_key:
            kwargs["client_kwargs"] = {"headers": {"Authorization": f"Bearer {api_key}"}}
        if base_url:
            kwargs["base_url"] = base_url
        return OllamaEmbeddings(**kwargs)


class OpenAIStrategy(ProviderStrategy):
    """OpenAI 官方及标准 OpenAI 兼容网关策略（langchain-openai）。"""

    provider_name = "openai"

    @property
    def sdk_provider(self) -> str:
        return "openai"

    def _apply_safe_http_clients(self, kwargs: dict[str, Any]) -> None:
        kwargs.setdefault("http_client", create_safe_sync_client())
        kwargs.setdefault("http_async_client", create_safe_async_client())

    def _apply_model_params(self, spec: ModelSpec, kwargs: dict[str, Any]) -> None:
        super()._apply_model_params(spec, kwargs)
        self._apply_safe_http_clients(kwargs)
        if spec.disable_thinking:
            extra_body = dict(kwargs.get("extra_body") or {})
            extra_body.setdefault("thinking", {"type": "disabled"})
            kwargs["extra_body"] = extra_body

    def create_embedding(
        self,
        spec: EmbeddingSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> Embeddings:
        kwargs: dict[str, Any] = {
            "model": spec.upstream_name or spec.name,
            "dimensions": spec.dimensions,
            # 必须关闭本地 tiktoken 预分词（OpenAI 兼容厂商 Embeddings 仅接受字符串数组）
            "check_embedding_ctx_length": False,
            "chunk_size": 10,
            "http_client": create_safe_sync_client(),
            "http_async_client": create_safe_async_client(),
        }
        if api_key:
            kwargs["api_key"] = api_key
        if base_url:
            kwargs["base_url"] = base_url
        return OpenAIEmbeddings(**kwargs)


class DashScopeStrategy(OpenAIStrategy):
    """阿里云百炼（DashScope / Qwen）平台策略：优先使用 langchain-qwq (ChatQwen)，并支持原生 Rerank。"""

    provider_name = "dashscope"

    def _apply_model_params(self, spec: ModelSpec, kwargs: dict[str, Any]) -> None:
        if spec.max_tokens is not None:
            kwargs["max_tokens"] = spec.max_tokens
        self._apply_safe_http_clients(kwargs)
        if spec.disable_thinking:
            extra_body = dict(kwargs.get("extra_body") or {})
            extra_body.setdefault("enable_thinking", False)
            kwargs["extra_body"] = extra_body

    def create_chat(
        self,
        spec: ModelSpec,
        *,
        api_key: str,
        base_url: str,
        init_fn: Callable[..., BaseChatModel],
    ) -> BaseChatModel:
        if _has_package("langchain_qwq"):
            from langchain_qwq import ChatQwen

            kwargs: dict[str, Any] = {
                "model": spec.upstream_name or spec.name,
                **spec.extra_kwargs,
            }
            if spec.temperature is not None:
                kwargs["temperature"] = spec.temperature
            if spec.max_tokens is not None:
                kwargs["max_tokens"] = spec.max_tokens
            if base_url:
                kwargs["base_url"] = base_url
            if api_key:
                kwargs["api_key"] = api_key
            if spec.disable_thinking:
                kwargs["enable_thinking"] = False
            self._apply_safe_http_clients(kwargs)
            return ChatQwen(**kwargs)
        return super().create_chat(spec, api_key=api_key, base_url=base_url, init_fn=init_fn)

    def create_reranker(
        self,
        spec: RerankSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> DashScopeReranker:
        return DashScopeReranker(
            model_name=spec.upstream_name or spec.name,
            api_key=api_key,
            base_url=base_url or "https://dashscope.aliyuncs.com/compatible-mode/v1",
        )


class DeepSeekStrategy(OpenAIStrategy):
    """DeepSeek 平台策略（langchain-deepseek，缺失包时回退至 OpenAI 兼容协议）。"""

    provider_name = "deepseek"

    @property
    def sdk_provider(self) -> str:
        return "deepseek" if _has_package("langchain_deepseek") else "openai"

    def create_embedding(
        self,
        spec: EmbeddingSpec,
        *,
        api_key: str,
        base_url: str,
    ) -> Embeddings:
        raise ValueError("平台 'deepseek' 暂不支持向量模型")


_PROVIDER_STRATEGIES: dict[str, ProviderStrategy] = {}


def register_provider_strategy(strategy: ProviderStrategy) -> None:
    """向全局策略表注册平台客户端适配器。"""
    _PROVIDER_STRATEGIES[strategy.provider_name] = strategy


def get_provider_strategy(provider_name: str) -> ProviderStrategy:
    """按平台标识获取客户端构造策略；未知平台抛出清晰错误。"""
    strategy = _PROVIDER_STRATEGIES.get(provider_name)
    if strategy is None:
        raise ValueError(f"暂不支持平台 '{provider_name}' 的客户端适配策略")
    return strategy


for _strategy in (
    OllamaStrategy(),
    DashScopeStrategy(),
    OpenAIStrategy(),
    DeepSeekStrategy(),
):
    register_provider_strategy(_strategy)
