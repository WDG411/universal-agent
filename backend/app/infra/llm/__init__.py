# 模型基础设施的公共入口。应用启动加载一次注册表，调用侧按明确的模型 ID 或职责取已注册客户端。

from collections import OrderedDict
from collections.abc import Sequence  # 引入 Sequence，供下文使用。
import time
from typing import Any  # 引入 Any，供下文使用。

from langchain_core.embeddings import Embeddings  # 引入 Embeddings，供下文使用。
from langchain_core.language_models import BaseChatModel  # 引入 BaseChatModel，供下文使用。
from langchain_core.runnables import Runnable  # 引入 Runnable，供下文使用。

# 引入供本文件共用的 EmbeddingSpec、ModelFactory、ModelSpec、ProviderSpec。
from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .registry import ModelNotFoundError, ModelRegistry  # 引入供本文件共用的 ModelNotFoundError、ModelRegistry。
from .rerank import DashScopeReranker, RerankItem  # 引入供本文件共用的 DashScopeReranker、RerankItem。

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

# 对话模型可附带工具绑定、流式设置或回退能力，配置仍由注册表统一管理。
def get_chat_model(  # 对话模型可附带工具绑定、流式设置或回退能力，配置仍由注册表统一管理。
    model_name: str,  # 传入模型名称。
    *,  # 后续参数只能按名称传入。
    user_id: int,
    tools: Sequence[Any] | None = None,  # 传入可绑定的工具集合。
    disable_streaming: bool = False,  # 接收参数 disable_streaming，类型由签名约束。
    with_fallback: bool = True,  # 接收参数 with_fallback，类型由签名约束。
) -> BaseChatModel | Runnable[Any, Any]:  # 使用Any作为当前表达式的输入。
    """按显式传入的 model_name 获取对话模型实例（禁止隐式回退）"""
    if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
        raise ValueError("调用 get_chat_model 时必须显式传入 model_name，禁止隐式回退到默认模型")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.for_user(user_id).get(  # 返回查找指定键并允许按默认值处理缺失。
        model_name,  # 为返回值组装当前分项。
        tools=tools,  # 提供可绑定的工具集合。
        disable_streaming=disable_streaming,  # 控制内部模型结果是否跳过流式输出。
        with_fallback=with_fallback,  # 控制模型请求失败时是否允许改用备用模型。
    )  # 结束 model_registry.get 的参数列表。


# 通过职责绑定解析当前模型 ID，调用者无需硬编码提供商名称。
def get_role_model(  # 通过职责绑定解析当前模型 ID，调用者无需硬编码提供商名称。
    role: str,  # 传入模型职责。
    *,  # 后续参数只能按名称传入。
    user_id: int,
    tools: Sequence[Any] | None = None,  # 传入可绑定的工具集合。
    disable_streaming: bool = False,  # 接收参数 disable_streaming，类型由签名约束。
    with_fallback: bool = True,  # 接收参数 with_fallback，类型由签名约束。
) -> BaseChatModel | Runnable[Any, Any]:  # 使用Any作为当前表达式的输入。
    """按显式传入的内部职能名（如 'normal' / 'router'）获取对话模型实例"""
    if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
        raise ValueError("调用 get_role_model 时必须显式传入 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.for_user(user_id).get_by_role(  # 返回读取 by_role。
        role,  # 为返回值组装当前分项。
        tools=tools,  # 提供可绑定的工具集合。
        disable_streaming=disable_streaming,  # 控制内部模型结果是否跳过流式输出。
        with_fallback=with_fallback,  # 控制模型请求失败时是否允许改用备用模型。
    )  # 结束 model_registry.get_by_role 的参数列表。


# 使用具体模型生成与索引相容的向量。
def get_embedding_model(model_name: str, *, user_id: int) -> Embeddings:  # 使用具体模型生成与索引相容的向量。
    """按显式传入的向量模型名获取 Embeddings 实例"""
    if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
        raise ValueError("调用 get_embedding_model 时必须显式传入 model_name")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.for_user(user_id).get_embedding(model_name)  # 返回读取 embedding。


# 从职责取得向量客户端，保持默认配置的解析入口一致。
def get_role_embedding(role: str, *, user_id: int) -> Embeddings:  # 从职责取得向量客户端，保持默认配置的解析入口一致。
    """按显式职能名（如 'embedding'）获取 Embeddings 实例"""
    if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
        raise ValueError("调用 get_role_embedding 时必须显式传入 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.for_user(user_id).get_embedding_by_role(role)  # 返回读取 embedding_by_role。


# 按已注册型号选择用于检索排序的客户端。
def get_reranker(model_name: str, *, user_id: int) -> DashScopeReranker:  # 按已注册型号选择用于检索排序的客户端。
    """按显式重排模型名获取 DashScopeReranker 实例"""
    if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
        raise ValueError("调用 get_reranker 时必须显式传入 model_name")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.for_user(user_id).get_reranker(model_name)  # 返回读取 reranker。


# 根据职责默认值选择重排模型。
def get_role_reranker(role: str, *, user_id: int) -> DashScopeReranker:  # 根据职责默认值选择重排模型。
    """按显式职能名（如 'rerank'）获取 DashScopeReranker 实例"""
    if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
        raise ValueError("调用 get_role_reranker 时必须显式传入 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.for_user(user_id).get_reranker_by_role(role)  # 返回读取 reranker_by_role。


__all__ = [  # 列出此模块明确对外提供的符号。
    "DashScopeReranker",  # 附加这行文字到当前模板或固定值。
    "EmbeddingSpec",  # 附加这行文字到当前模板或固定值。
    "ModelFactory",  # 附加这行文字到当前模板或固定值。
    "ModelNotFoundError",  # 附加这行文字到当前模板或固定值。
    "ModelRegistry",  # 附加这行文字到当前模板或固定值。
    "ModelSpec",  # 附加这行文字到当前模板或固定值。
    "ProviderSpec",  # 附加这行文字到当前模板或固定值。
    "RerankItem",  # 附加这行文字到当前模板或固定值。
    "RerankSpec",  # 附加这行文字到当前模板或固定值。
    "get_chat_model",  # 附加这行文字到当前模板或固定值。
    "get_embedding_model",  # 附加这行文字到当前模板或固定值。
    "get_reranker",  # 附加这行文字到当前模板或固定值。
    "get_role_embedding",  # 附加这行文字到当前模板或固定值。
    "get_role_model",  # 附加这行文字到当前模板或固定值。
    "get_role_reranker",  # 附加这行文字到当前模板或固定值。
    "model_registry",  # 附加这行文字到当前模板或固定值。
]  # 结束当前集合。
