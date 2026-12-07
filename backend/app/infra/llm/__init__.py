# 模型基础设施的公共入口。应用启动加载一次注册表，调用侧按明确的模型 ID 或职责取已注册客户端。

from collections import OrderedDict
from collections.abc import Sequence
import time
from typing import Any

from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel
from langchain_core.runnables import Runnable

from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .registry import ModelNotFoundError, ModelRegistry
from .rerank import DashScopeReranker, RerankItem
from .strategies import ProviderStrategy, get_provider_strategy, register_provider_strategy


class ModelRuntime:
    """按账号隔离的进程内模型目录 LRU 缓存，淘汰与替换时延迟释放旧连接池。"""

    def __init__(self, *, max_users: int = 128, retire_grace_seconds: float = 60.0) -> None:
        if max_users < 1:
            raise ValueError("max_users 必须大于 0")
        self._max_users = max_users
        self._retire_grace_seconds = retire_grace_seconds
        self._catalogs: OrderedDict[int, tuple[int, ModelRegistry]] = OrderedDict()
        self._retired: list[tuple[float, ModelRegistry]] = []

    def is_cached(self, user_id: int) -> bool:
        return user_id in self._catalogs

    def cached_user_ids(self) -> tuple[int, ...]:
        return tuple(self._catalogs.keys())

    def for_user(self, user_id: int) -> ModelRegistry:
        snapshot = self._catalogs.get(user_id)
        if snapshot is None:
            return ModelRegistry()
        self._catalogs.move_to_end(user_id)
        return snapshot[1]

    def version(self, user_id: int) -> int:
        snapshot = self._catalogs.get(user_id)
        return snapshot[0] if snapshot is not None else -1

    def install(self, user_id: int, version: int, replacement: ModelRegistry) -> None:
        now = time.monotonic()
        current = self._catalogs.get(user_id)
        if current is not None and version <= current[0]:
            self._retired.append((now, replacement))
            return
        if current is not None:
            # Existing streams may still hold clients from the previous snapshot.
            self._retired.append((now, current[1]))
        self._catalogs[user_id] = (version, replacement)
        self._catalogs.move_to_end(user_id)
        while len(self._catalogs) > self._max_users:
            _, (_, evicted) = self._catalogs.popitem(last=False)
            self._retired.append((now, evicted))

    async def drain_retired(self, *, force: bool = False) -> int:
        """关闭已过宽限期（或 force=True 时的全部）已淘汰/已替换目录的底层连接池。"""
        if not self._retired:
            return 0
        now = time.monotonic()
        ready: list[ModelRegistry] = []
        remaining: list[tuple[float, ModelRegistry]] = []
        for retired_at, catalog in self._retired:
            if force or (now - retired_at) >= self._retire_grace_seconds:
                ready.append(catalog)
            else:
                remaining.append((retired_at, catalog))
        self._retired = remaining
        for catalog in ready:
            await catalog.aclose()
        return len(ready)

    async def aclose(self) -> None:
        active = [entry[1] for entry in self._catalogs.values()]
        retired = [catalog for _, catalog in self._retired]
        self._catalogs.clear()
        self._retired.clear()
        for catalog in [*active, *retired]:
            await catalog.aclose()


model_registry = ModelRuntime()


def get_chat_model(
    model_name: str,
    *,
    user_id: int,
    tools: Sequence[Any] | None = None,
    disable_streaming: bool = False,
    with_fallback: bool = True,
) -> BaseChatModel | Runnable[Any, Any]:
    """按显式传入的 model_name 获取对话模型实例（禁止隐式回退）。"""
    if not model_name or not model_name.strip():
        raise ValueError("调用 get_chat_model 时必须显式传入 model_name，禁止隐式回退到默认模型")
    return model_registry.for_user(user_id).get(
        model_name,
        tools=tools,
        disable_streaming=disable_streaming,
        with_fallback=with_fallback,
    )


def get_role_model(
    role: str,
    *,
    user_id: int,
    tools: Sequence[Any] | None = None,
    disable_streaming: bool = False,
    with_fallback: bool = True,
) -> BaseChatModel | Runnable[Any, Any]:
    """按显式传入的内部职能名（如 'normal' / 'router'）获取对话模型实例。"""
    if not role or not role.strip():
        raise ValueError("调用 get_role_model 时必须显式传入 role 名称")
    return model_registry.for_user(user_id).get_by_role(
        role,
        tools=tools,
        disable_streaming=disable_streaming,
        with_fallback=with_fallback,
    )


def get_embedding_model(model_name: str, *, user_id: int) -> Embeddings:
    """按显式传入的向量模型名获取 Embeddings 实例。"""
    if not model_name or not model_name.strip():
        raise ValueError("调用 get_embedding_model 时必须显式传入 model_name")
    return model_registry.for_user(user_id).get_embedding(model_name)


def get_role_embedding(role: str, *, user_id: int) -> Embeddings:
    """按显式职能名（如 'embedding'）获取 Embeddings 实例。"""
    if not role or not role.strip():
        raise ValueError("调用 get_role_embedding 时必须显式传入 role 名称")
    return model_registry.for_user(user_id).get_embedding_by_role(role)


def get_reranker(model_name: str, *, user_id: int) -> DashScopeReranker:
    """按显式重排模型名获取 DashScopeReranker 实例。"""
    if not model_name or not model_name.strip():
        raise ValueError("调用 get_reranker 时必须显式传入 model_name")
    return model_registry.for_user(user_id).get_reranker(model_name)


def get_role_reranker(role: str, *, user_id: int) -> DashScopeReranker:
    """按显式职能名（如 'rerank'）获取 DashScopeReranker 实例。"""
    if not role or not role.strip():
        raise ValueError("调用 get_role_reranker 时必须显式传入 role 名称")
    return model_registry.for_user(user_id).get_reranker_by_role(role)


__all__ = [
    "DashScopeReranker",
    "EmbeddingSpec",
    "ModelFactory",
    "ModelNotFoundError",
    "ModelRegistry",
    "ModelSpec",
    "ProviderSpec",
    "ProviderStrategy",
    "RerankItem",
    "RerankSpec",
    "get_chat_model",
    "get_embedding_model",
    "get_provider_strategy",
    "get_reranker",
    "get_role_embedding",
    "get_role_model",
    "get_role_reranker",
    "model_registry",
    "register_provider_strategy",
]
