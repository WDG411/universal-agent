"""模型池注册表：从配置快照统一管理 Chat / Embedding / Reranker 模态缓存与职能绑定。"""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from contextlib import suppress
from hashlib import sha256
from typing import Any, Generic, TypeVar

import httpx
from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel
from langchain_core.runnables import Runnable

from app.core.config import load_merged_env
from app.core.exceptions import NotFoundError
from app.core.logging import get_logger

from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .rerank import Reranker

logger = get_logger(__name__)

TSpec = TypeVar("TSpec")
TClient = TypeVar("TClient")


class ModelNotFoundError(NotFoundError):
    """请求的模型名或内部职能绑定的模型未在 ModelRegistry 中注册（HTTP 404）。"""

    code = "MODEL_NOT_FOUND"
    message = "指定的模型不存在或尚未配置对应厂商密钥"


def _collect_httpx_clients(obj: Any) -> tuple[list[httpx.Client], list[httpx.AsyncClient]]:
    """递归提取 LangChain Chat / Embedding / Reranker 内部持有的同步与异步 httpx 客户端。"""
    sync_clients: dict[int, httpx.Client] = {}
    async_clients: dict[int, httpx.AsyncClient] = {}
    visited: set[int] = set()

    def _walk(node: Any, depth: int) -> None:
        if node is None or depth > 3:
            return
        node_id = id(node)
        if node_id in visited:
            return
        visited.add(node_id)
        if isinstance(node, httpx.AsyncClient):
            async_clients[node_id] = node
            return
        if isinstance(node, httpx.Client):
            sync_clients[node_id] = node
            return
        for attr in (
            "http_client",
            "http_async_client",
            "root_client",
            "root_async_client",
            "client",
            "async_client",
            "_client",
            "_async_client",
        ):
            child = getattr(node, attr, None)
            if child is not None:
                _walk(child, depth + 1)

    _walk(obj, 0)
    return list(sync_clients.values()), list(async_clients.values())


class _ModalStore(Generic[TSpec, TClient]):
    """泛型单模态规格与客户端懒加载缓存池，收敛 Chat / Embedding / Reranker 重复样板代码。"""

    def __init__(
        self,
        *,
        label: str,
        builder: Callable[[TSpec, ProviderSpec], TClient],
        on_client_added: Callable[[TClient], None] | None = None,
    ) -> None:
        self._label = label
        self._builder = builder
        self._on_client_added = on_client_added
        self.specs: dict[str, TSpec] = {}
        self.clients: dict[str, TClient] = {}

    def clear(self) -> None:
        self.specs.clear()
        self.clients.clear()

    def register_spec(self, name: str, spec: TSpec) -> None:
        self.specs[name] = spec
        self.clients.pop(name, None)

    def register_client(self, name: str, client: TClient) -> None:
        self.clients[name] = client
        if self._on_client_added is not None:
            self._on_client_added(client)

    def contains(self, name: str) -> bool:
        return name in self.clients or name in self.specs

    def list_names(self) -> list[str]:
        return list(dict.fromkeys([*self.specs.keys(), *self.clients.keys()]))

    def get_spec(self, name: str) -> TSpec | None:
        return self.specs.get(name)

    def get_or_create(
        self,
        name: str,
        providers: Mapping[str, ProviderSpec],
        *,
        empty_error: str,
    ) -> TClient:
        if not name or not name.strip():
            raise ValueError(empty_error)
        cached = self.clients.get(name)
        if cached is not None:
            return cached
        spec = self.specs.get(name)
        if spec is None:
            raise ModelNotFoundError(f"{self._label} '{name}' 未注册或未配置对应 API Key")
        provider_name = getattr(spec, "provider")
        provider_spec = providers.get(provider_name)
        if provider_spec is None:
            raise ModelNotFoundError(f"{self._label} '{name}' 对应的厂商 '{provider_name}' 未定义")
        client = self._builder(spec, provider_spec)
        self.clients[name] = client
        if self._on_client_added is not None:
            self._on_client_added(client)
        return client


class ModelRegistry:
    """模型注册表：统一管理 Chat / Embedding / Reranker 实例缓存与内部职能（role）映射。"""

    def __init__(
        self,
        *,
        factory: ModelFactory | None = None,
        env: Mapping[str, str] | None = None,
    ) -> None:
        self._factory = factory or ModelFactory()
        self._env: Mapping[str, str] = env if env is not None else load_merged_env()
        self._providers: dict[str, ProviderSpec] = {}
        self._tracked_sync_clients: dict[int, httpx.Client] = {}
        self._tracked_async_clients: dict[int, httpx.AsyncClient] = {}
        self._chat: _ModalStore[ModelSpec, BaseChatModel] = _ModalStore(
            label="模型",
            builder=lambda spec, provider: self._factory.create(spec, provider, self._env),
            on_client_added=self._track_http_clients,
        )
        self._embedding: _ModalStore[EmbeddingSpec, Embeddings] = _ModalStore(
            label="向量模型",
            builder=lambda spec, provider: self._factory.create_embedding(spec, provider, self._env),
            on_client_added=self._track_http_clients,
        )
        self._rerank: _ModalStore[RerankSpec, Reranker] = _ModalStore(
            label="重排模型",
            builder=lambda spec, provider: self._factory.create_reranker(spec, provider, self._env),
            on_client_added=self._track_http_clients,
        )
        self._roles: dict[str, str] = {}
        self._initialized: bool = False

    def _track_http_clients(self, client_obj: Any) -> None:
        sync_list, async_list = _collect_httpx_clients(client_obj)
        for sync_client in sync_list:
            self._tracked_sync_clients[id(sync_client)] = sync_client
        for async_client in async_list:
            self._tracked_async_clients[id(async_client)] = async_client

    @property
    def is_initialized(self) -> bool:
        return self._initialized

    def _has_required_key(self, provider_spec: ProviderSpec, target_name: str) -> bool:
        if provider_spec.api_key_env and not (
            provider_spec.api_key or self._env.get(provider_spec.api_key_env, "").strip()
        ):
            logger.info(
                "跳过未配置密钥的模型",
                model_name=target_name,
                provider=provider_spec.name,
                missing_env=provider_spec.api_key_env,
            )
            return False
        return True

    def _require_provider(self, model_name: str, provider_name: str) -> ProviderSpec:
        provider_spec = self._providers.get(provider_name)
        if provider_spec is None:
            raise ValueError(f"模型 '{model_name}' 引用了未定义的 provider '{provider_name}'")
        return provider_spec

    def clear(self) -> None:
        """清空所有厂商、三模态规格/客户端缓存与角色绑定。"""
        self._providers.clear()
        self._chat.clear()
        self._embedding.clear()
        self._rerank.clear()
        self._roles.clear()
        self._initialized = False

    def load_config(self, raw: Mapping[str, Any], *, eager: bool = False) -> ModelRegistry:
        """从完整目录快照加载提供商、三模态规格与角色绑定；可选预热全部客户端。"""
        self.clear()

        for provider_name, cfg in (raw.get("providers") or {}).items():
            self.register_provider(
                ProviderSpec(
                    name=str(provider_name),
                    model_provider=str(cfg["model_provider"]),
                    api_key_env=str(cfg.get("api_key_env") or ""),
                    base_url_env=str(cfg.get("base_url_env") or ""),
                    default_base_url=str(cfg.get("default_base_url") or ""),
                    base_url=str(cfg.get("base_url") or ""),
                    api_key=str(cfg.get("api_key") or ""),
                )
            )

        skipped_models: list[str] = []

        for model_name, cfg in (raw.get("models") or {}).items():
            name = str(model_name)
            provider_spec = self._require_provider(name, str(cfg["provider"]))
            if not self._has_required_key(provider_spec, name):
                skipped_models.append(name)
                continue
            self.register_spec(
                ModelSpec(
                    name=name,
                    provider=provider_spec.name,
                    temperature=float(cfg["temperature"]) if cfg.get("temperature") is not None else None,
                    max_tokens=int(cfg["max_tokens"]) if cfg.get("max_tokens") is not None else None,
                    disable_thinking=bool(cfg.get("disable_thinking", False)),
                    fallback_model=str(cfg["fallback_model"]) if cfg.get("fallback_model") else None,
                    extra_kwargs=dict(cfg.get("extra_kwargs") or {}),
                    upstream_name=str(cfg.get("upstream_name") or ""),
                )
            )

        for emb_name, cfg in (raw.get("embeddings") or {}).items():
            name = str(emb_name)
            provider_spec = self._require_provider(name, str(cfg["provider"]))
            if not self._has_required_key(provider_spec, name):
                skipped_models.append(name)
                continue
            self._embedding.register_spec(
                name,
                EmbeddingSpec(
                    name=name,
                    provider=provider_spec.name,
                    dimensions=int(cfg.get("dimensions", 1024)),
                    index_key=str(cfg.get("index_key") or name),
                    upstream_name=str(cfg.get("upstream_name") or ""),
                ),
            )

        for rk_name, cfg in (raw.get("rerankers") or {}).items():
            name = str(rk_name)
            provider_spec = self._require_provider(name, str(cfg["provider"]))
            if not self._has_required_key(provider_spec, name):
                skipped_models.append(name)
                continue
            self._rerank.register_spec(
                name,
                RerankSpec(
                    name=name,
                    provider=provider_spec.name,
                    upstream_name=str(cfg.get("upstream_name") or ""),
                ),
            )

        for role_name, model_name in (raw.get("roles") or {}).items():
            if model_name:
                self.bind_role(str(role_name), str(model_name))

        if eager:
            self.warm_up()

        self._initialized = True
        logger.info(
            "LLM 模型注册表加载完成",
            eager=eager,
            providers=list(self._providers.keys()),
            loaded_models=self.list_models(),
            loaded_embeddings=self.list_embeddings(),
            loaded_rerankers=self.list_rerankers(),
            instantiated_models=list(self._chat.clients.keys()),
            skipped_models=skipped_models,
            roles=dict(self._roles),
        )
        return self

    def warm_up(self) -> list[str]:
        """预实例化所有已注册规格的模型实例（Chat + Embedding + Reranker），提前暴露配置错误。"""
        loaded: list[str] = []
        for model_name, spec in self._chat.specs.items():
            provider_spec = self._providers[spec.provider]
            self._get_or_create(model_name)
            loaded.append(model_name)
            logger.info(
                "已实例化对话模型",
                model_name=model_name,
                provider=spec.provider,
                sdk_provider=provider_spec.model_provider,
                temperature=spec.temperature,
                max_tokens=spec.max_tokens,
                disable_thinking=spec.disable_thinking,
                fallback_model=spec.fallback_model,
            )

        for emb_name, emb_spec in self._embedding.specs.items():
            self.get_embedding(emb_name)
            logger.info(
                "已实例化向量模型",
                model_name=emb_name,
                provider=emb_spec.provider,
                dimensions=emb_spec.dimensions,
            )

        for rk_name, rk_spec in self._rerank.specs.items():
            self.get_reranker(rk_name)
            logger.info(
                "已实例化重排模型",
                model_name=rk_name,
                provider=rk_spec.provider,
            )

        return loaded

    def register_provider(self, provider: ProviderSpec) -> None:
        self._providers[provider.name] = provider

    def register_spec(self, spec: ModelSpec) -> None:
        self._chat.register_spec(spec.name, spec)

    def register_model(self, model_name: str, model: BaseChatModel) -> None:
        self._chat.register_client(model_name, model)

    def register_reranker(self, model_name: str, reranker: Reranker) -> None:
        self._rerank.register_client(model_name, reranker)

    def bind_role(self, role: str, model_name: str) -> None:
        self._roles[role] = model_name

    def resolve_role(self, role: str) -> str:
        if not role or not role.strip():
            raise ValueError("调用 resolve_role 时必须显式传入非空 role 名称")
        model_name = self._roles.get(role)
        if not model_name:
            raise ModelNotFoundError(f"内部职能 '{role}' 尚未配置默认模型")
        return model_name

    def ensure_exists(self, model_name: str) -> None:
        if not model_name or not self._chat.contains(model_name):
            raise ModelNotFoundError(f"模型 '{model_name}' 未注册或未配置对应 API Key")

    def list_models(self) -> list[str]:
        return self._chat.list_names()

    def list_embeddings(self) -> list[str]:
        return self._embedding.list_names()

    def list_rerankers(self) -> list[str]:
        return self._rerank.list_names()

    def list_roles(self) -> dict[str, str]:
        return dict(self._roles)

    def _get_or_create(self, model_name: str) -> BaseChatModel:
        return self._chat.get_or_create(
            model_name,
            self._providers,
            empty_error="必须显式传入非空 model_name",
        )

    def get(
        self,
        model_name: str,
        *,
        tools: Sequence[Any] | None = None,
        disable_streaming: bool = False,
        with_fallback: bool = True,
    ) -> BaseChatModel | Runnable[Any, Any]:
        """按显式模型名获取聊天客户端，并按需附加工具绑定、备用回退与静默流式标签。"""
        if not model_name or not model_name.strip():
            raise ValueError("调用 ModelRegistry.get 时必须显式传入非空 model_name")

        base_model = self._get_or_create(model_name)
        if disable_streaming and hasattr(base_model, "disable_streaming") and callable(
            getattr(base_model, "model_copy", None)
        ):
            base_model = base_model.model_copy(update={"disable_streaming": True})
        result: BaseChatModel | Runnable[Any, Any] = (
            base_model.bind_tools(list(tools)) if tools else base_model
        )

        spec = self._chat.get_spec(model_name)
        if (
            with_fallback
            and spec is not None
            and spec.fallback_model
            and spec.fallback_model != model_name
            and self._chat.contains(spec.fallback_model)
        ):
            backup_base = self._get_or_create(spec.fallback_model)
            backup_runnable: BaseChatModel | Runnable[Any, Any] = (
                backup_base.bind_tools(list(tools)) if tools else backup_base
            )
            result = result.with_fallbacks([backup_runnable])

        if disable_streaming:
            result = result.with_config({"tags": ["nostream"]})

        return result

    def get_by_role(
        self,
        role: str,
        *,
        tools: Sequence[Any] | None = None,
        disable_streaming: bool = False,
        with_fallback: bool = True,
    ) -> BaseChatModel | Runnable[Any, Any]:
        return self.get(
            self.resolve_role(role),
            tools=tools,
            disable_streaming=disable_streaming,
            with_fallback=with_fallback,
        )

    def embedding_index_key(self, model_name: str) -> str:
        spec = self._embedding.get_spec(model_name)
        if spec is None:
            raise ModelNotFoundError(f"向量模型 '{model_name}' 不可用")
        return spec.index_key

    def embedding_connection_key(self, model_name: str) -> bytes:
        spec = self._embedding.get_spec(model_name)
        if spec is None:
            raise ModelNotFoundError(f"向量模型 '{model_name}' 不可用")
        provider = self._providers[spec.provider]
        key, url = self._factory.resolve_auth(provider, self._env)
        return sha256(f"{url}\0{key}".encode()).digest()

    def get_embedding(self, model_name: str) -> Embeddings:
        """按显式模型名获取向量模型实例。"""
        return self._embedding.get_or_create(
            model_name,
            self._providers,
            empty_error="调用 get_embedding 时必须显式传入 model_name",
        )

    def get_embedding_by_role(self, role: str) -> Embeddings:
        return self.get_embedding(self.resolve_role(role))

    def get_reranker(self, model_name: str) -> Reranker:
        """按显式模型名获取重排模型客户端。"""
        return self._rerank.get_or_create(
            model_name,
            self._providers,
            empty_error="调用 get_reranker 时必须显式传入 model_name",
        )

    def get_reranker_by_role(self, role: str) -> Reranker:
        return self.get_reranker(self.resolve_role(role))

    async def aclose(self) -> None:
        """热替换或应用关闭时统一释放 Chat / Embedding / Reranker 持有的全部 HTTP 连接池。"""
        for reranker in self._rerank.clients.values():
            self._track_http_clients(reranker)
            with suppress(Exception):
                await reranker.aclose()
        for chat_client in self._chat.clients.values():
            self._track_http_clients(chat_client)
        for emb_client in self._embedding.clients.values():
            self._track_http_clients(emb_client)

        async_clients = list(self._tracked_async_clients.values())
        sync_clients = list(self._tracked_sync_clients.values())
        self._tracked_async_clients.clear()
        self._tracked_sync_clients.clear()

        for async_client in async_clients:
            if not async_client.is_closed:
                with suppress(Exception):
                    await async_client.aclose()
        for sync_client in sync_clients:
            if not sync_client.is_closed:
                with suppress(Exception):
                    sync_client.close()


__all__ = ["ModelNotFoundError", "ModelRegistry", "Reranker"]
