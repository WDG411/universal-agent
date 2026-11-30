from __future__ import annotations

from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel
from langchain_core.runnables import Runnable
import yaml

from app.core.config import load_merged_env
from app.core.exceptions import NotFoundError
from app.core.logging import get_logger

from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .rerank import DashScopeReranker

logger = get_logger(__name__)


class ModelNotFoundError(NotFoundError):
    """请求的模型名或内部职能绑定的模型未在 ModelRegistry 中注册（HTTP 404）"""

    code = "MODEL_NOT_FOUND"
    message = "指定的模型不存在或尚未配置对应厂商密钥"


class ModelRegistry:
    """模型注册表：统一管理 Chat / Embedding / Reranker 实例缓存与内部职能（role）映射"""

    def __init__(
        self,
        *,
        factory: ModelFactory | None = None,
        env: Mapping[str, str] | None = None,
    ) -> None:
        self._factory = factory or ModelFactory()
        self._env: Mapping[str, str] = env if env is not None else load_merged_env()
        self._providers: dict[str, ProviderSpec] = {}
        self._specs: dict[str, ModelSpec] = {}
        self._models: dict[str, BaseChatModel] = {}
        self._embedding_specs: dict[str, EmbeddingSpec] = {}
        self._embeddings: dict[str, Embeddings] = {}
        self._rerank_specs: dict[str, RerankSpec] = {}
        self._rerankers: dict[str, DashScopeReranker] = {}
        self._roles: dict[str, str] = {}
        self._initialized: bool = False

    @property
    def is_initialized(self) -> bool:
        return self._initialized

    def _has_required_key(self, provider_spec: ProviderSpec, target_name: str) -> bool:
        if provider_spec.api_key_env and not self._env.get(provider_spec.api_key_env, "").strip():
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

    def load_yaml(self, yaml_path: Path, *, eager: bool = False) -> ModelRegistry:
        """从 config/models.yaml 加载声明式配置；eager=True 时在启动期预实例化全部模型并打印日志"""
        if not yaml_path.exists():
            raise FileNotFoundError(f"模型配置文件不存在: {yaml_path}")

        raw = yaml.safe_load(yaml_path.read_text(encoding="utf-8")) or {}
        self._providers.clear()
        self._specs.clear()
        self._models.clear()
        self._embedding_specs.clear()
        self._embeddings.clear()
        self._rerank_specs.clear()
        self._rerankers.clear()
        self._roles.clear()

        for provider_name, cfg in (raw.get("providers") or {}).items():
            self.register_provider(
                ProviderSpec(
                    name=str(provider_name),
                    model_provider=str(cfg["model_provider"]),
                    api_key_env=str(cfg.get("api_key_env") or ""),
                    base_url_env=str(cfg.get("base_url_env") or ""),
                )
            )

        skipped_models: list[str] = []
        for model_name, cfg in (raw.get("models") or {}).items():
            provider_spec = self._require_provider(str(model_name), str(cfg["provider"]))
            if not self._has_required_key(provider_spec, str(model_name)):
                skipped_models.append(str(model_name))
                continue
            self.register_spec(
                ModelSpec(
                    name=str(model_name),
                    provider=provider_spec.name,
                    temperature=float(cfg["temperature"]) if cfg.get("temperature") is not None else None,
                    max_tokens=int(cfg["max_tokens"]) if cfg.get("max_tokens") is not None else None,
                    disable_thinking=bool(cfg.get("disable_thinking", False)),
                    fallback_model=str(cfg["fallback_model"]) if cfg.get("fallback_model") else None,
                    extra_kwargs=dict(cfg.get("extra_kwargs") or {}),
                )
            )

        for emb_name, cfg in (raw.get("embeddings") or {}).items():
            provider_spec = self._require_provider(str(emb_name), str(cfg["provider"]))
            if not self._has_required_key(provider_spec, str(emb_name)):
                skipped_models.append(str(emb_name))
                continue
            self._embedding_specs[str(emb_name)] = EmbeddingSpec(
                name=str(emb_name),
                provider=provider_spec.name,
                dimensions=int(cfg.get("dimensions", 1024)),
            )

        for rk_name, cfg in (raw.get("rerankers") or {}).items():
            provider_spec = self._require_provider(str(rk_name), str(cfg["provider"]))
            if not self._has_required_key(provider_spec, str(rk_name)):
                skipped_models.append(str(rk_name))
                continue
            self._rerank_specs[str(rk_name)] = RerankSpec(
                name=str(rk_name),
                provider=provider_spec.name,
            )

        for role_name, model_name in (raw.get("roles") or {}).items():
            if model_name:
                self.bind_role(str(role_name), str(model_name))

        if eager:
            self.warm_up()

        self._initialized = True
        logger.info(
            "LLM 模型注册表加载完成",
            config_path=str(yaml_path),
            eager=eager,
            providers=list(self._providers.keys()),
            loaded_models=self.list_models(),
            loaded_embeddings=self.list_embeddings(),
            loaded_rerankers=self.list_rerankers(),
            instantiated_models=list(self._models.keys()),
            skipped_models=skipped_models,
            roles=dict(self._roles),
        )
        return self

    @classmethod
    def from_yaml(
        cls,
        yaml_path: Path,
        *,
        env: Mapping[str, str] | None = None,
        factory: ModelFactory | None = None,
        eager: bool = False,
    ) -> ModelRegistry:
        registry = cls(factory=factory, env=env)
        return registry.load_yaml(yaml_path, eager=eager)

    def warm_up(self) -> list[str]:
        """预实例化所有已注册规格的模型实例（Chat + Embedding + Reranker），并输出启动日志"""
        loaded: list[str] = []
        for model_name, spec in self._specs.items():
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

        for emb_name, emb_spec in self._embedding_specs.items():
            self.get_embedding(emb_name)
            logger.info(
                "已实例化向量模型",
                model_name=emb_name,
                provider=emb_spec.provider,
                dimensions=emb_spec.dimensions,
            )

        for rk_name, rk_spec in self._rerank_specs.items():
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
        self._specs[spec.name] = spec
        self._models.pop(spec.name, None)

    def register_model(self, model_name: str, model: BaseChatModel) -> None:
        self._models[model_name] = model

    def bind_role(self, role: str, model_name: str) -> None:
        self._roles[role] = model_name

    def resolve_role(self, role: str) -> str:
        if not role or not role.strip():
            raise ValueError("调用 resolve_role 时必须显式传入非空 role 名称")
        model_name = self._roles.get(role)
        if not model_name:
            raise ModelNotFoundError(f"内部职能 '{role}' 尚未在 config/models.yaml 中绑定模型名")
        return model_name

    def ensure_exists(self, model_name: str) -> None:
        if not model_name or (model_name not in self._models and model_name not in self._specs):
            raise ModelNotFoundError(f"模型 '{model_name}' 未注册或未配置对应 API Key")

    def list_models(self) -> list[str]:
        return list(dict.fromkeys([*self._specs.keys(), *self._models.keys()]))

    def list_embeddings(self) -> list[str]:
        return list(dict.fromkeys([*self._embedding_specs.keys(), *self._embeddings.keys()]))

    def list_rerankers(self) -> list[str]:
        return list(dict.fromkeys([*self._rerank_specs.keys(), *self._rerankers.keys()]))

    def list_roles(self) -> dict[str, str]:
        return dict(self._roles)

    def _get_or_create(self, model_name: str) -> BaseChatModel:
        if not model_name or not model_name.strip():
            raise ValueError("必须显式传入非空 model_name")

        cached = self._models.get(model_name)
        if cached is not None:
            return cached

        spec = self._specs.get(model_name)
        if spec is None:
            raise ModelNotFoundError(f"模型 '{model_name}' 未注册或未配置对应 API Key")
        provider_spec = self._providers.get(spec.provider)
        if provider_spec is None:
            raise ModelNotFoundError(f"模型 '{model_name}' 对应的厂商 '{spec.provider}' 未定义")

        model = self._factory.create(spec, provider_spec, self._env)
        self._models[model_name] = model
        return model

    def get(
        self,
        model_name: str,
        *,
        tools: Sequence[Any] | None = None,
        disable_streaming: bool = False,
        with_fallback: bool = True,
    ) -> BaseChatModel | Runnable[Any, Any]:
        if not model_name or not model_name.strip():
            raise ValueError("调用 ModelRegistry.get 时必须显式传入非空 model_name")

        base_model = self._get_or_create(model_name)
        result: BaseChatModel | Runnable[Any, Any] = (
            base_model.bind_tools(list(tools)) if tools else base_model
        )

        spec = self._specs.get(model_name)
        if (
            with_fallback
            and spec is not None
            and spec.fallback_model
            and spec.fallback_model != model_name
            and (spec.fallback_model in self._specs or spec.fallback_model in self._models)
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
        model_name = self.resolve_role(role)
        return self.get(
            model_name,
            tools=tools,
            disable_streaming=disable_streaming,
            with_fallback=with_fallback,
        )

    def get_embedding(self, model_name: str) -> Embeddings:
        """按显式模型名获取向量模型实例"""
        if not model_name or not model_name.strip():
            raise ValueError("调用 get_embedding 时必须显式传入 model_name")
        cached = self._embeddings.get(model_name)
        if cached is not None:
            return cached

        spec = self._embedding_specs.get(model_name)
        if spec is None:
            raise ModelNotFoundError(f"向量模型 '{model_name}' 未注册或未配置对应 API Key")
        provider_spec = self._providers[spec.provider]
        embedding = self._factory.create_embedding(spec, provider_spec, self._env)
        self._embeddings[model_name] = embedding
        return embedding

    def get_embedding_by_role(self, role: str) -> Embeddings:
        return self.get_embedding(self.resolve_role(role))

    def get_reranker(self, model_name: str) -> DashScopeReranker:
        """按显式模型名获取重排模型客户端"""
        if not model_name or not model_name.strip():
            raise ValueError("调用 get_reranker 时必须显式传入 model_name")
        cached = self._rerankers.get(model_name)
        if cached is not None:
            return cached

        spec = self._rerank_specs.get(model_name)
        if spec is None:
            raise ModelNotFoundError(f"重排模型 '{model_name}' 未注册或未配置对应 API Key")
        provider_spec = self._providers[spec.provider]
        reranker = self._factory.create_reranker(spec, provider_spec, self._env)
        self._rerankers[model_name] = reranker
        return reranker

    def get_reranker_by_role(self, role: str) -> DashScopeReranker:
        return self.get_reranker(self.resolve_role(role))

    async def aclose(self) -> None:
        """应用关闭时释放重排客户端的 HTTP 长连接池"""
        for reranker in self._rerankers.values():
            await reranker.aclose()
