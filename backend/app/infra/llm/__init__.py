# 模型基础设施的公共入口。应用启动加载一次注册表，调用侧按明确的模型 ID 或职责取已注册客户端。

from collections.abc import Sequence  # 引入 Sequence，供下文使用。
from typing import Any  # 引入 Any，供下文使用。

from langchain_core.embeddings import Embeddings  # 引入 Embeddings，供下文使用。
from langchain_core.language_models import BaseChatModel  # 引入 BaseChatModel，供下文使用。
from langchain_core.runnables import Runnable  # 引入 Runnable，供下文使用。

# 引入供本文件共用的 EmbeddingSpec、ModelFactory、ModelSpec、ProviderSpec。
from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .registry import ModelNotFoundError, ModelRegistry  # 引入供本文件共用的 ModelNotFoundError、ModelRegistry。
from .rerank import DashScopeReranker, RerankItem  # 引入供本文件共用的 DashScopeReranker、RerankItem。

# 注册表代理持有最新数据库快照。一次方法调用始终使用同一份快照。
class ModelRuntime:  # 注册表代理持有最新数据库快照。一次方法调用始终使用同一份快照。
    def __init__(self) -> None:  # 初始化实例持有的依赖与内部状态。
        self.catalog = ModelRegistry()  # 创建 ModelRegistry 实例，结果存入self.catalog。
        self.version = -1  # 设置self.version。
        self._retired: list[ModelRegistry] = []  # 设置self._retired并声明其类型。

    def __getattr__(self, name: str) -> Any:  # 声明 __getattr__ 入口，具体输入和返回值由签名约束。
        # 取出绑定到当前快照的方法，后续同一次方法调用不会跳到另一份字典。
        return getattr(self.catalog, name)  # 返回getattr 的结果。

    def install(self, version: int, replacement: ModelRegistry) -> None:  # 声明 install 入口，具体输入和返回值由签名约束。
        # 可能同时收到本进程修改和监听通知。单调版本防止较慢分支覆盖较新的目录。
        if version <= self.version:  # 仅当条件成立时执行：version最多为当前实例的 version。
            return  # 提前退出本步骤并保留既有结果。
        # 旧模型客户端可能仍被流式请求持有，生命周期结束时再统一关闭。
        self._retired.append(self.catalog)  # 把当前项追加到末尾。
        # 指针替换一次发布完整目录，避免读到只刷新了一半的类型或职责。
        self.catalog = replacement  # 设置self.catalog。
        self.version = version  # 设置self.version。

    async def aclose(self) -> None:  # 关闭异步资源。
        # 关闭排序客户端所持的 HTTP 连接池，包括被其他配置版本替换的实例。
        for catalog in [self.catalog, *self._retired]:  # 逐项处理有序列表中的 catalog。
            await catalog.aclose()  # 等待关闭异步资源完成。
        # TestClient 和应用重启会重新装配；新生命周期从数据库重建。
        self.catalog = ModelRegistry()  # 创建 ModelRegistry 实例，结果存入self.catalog。
        self.version = -1  # 设置self.version。
        self._retired.clear()  # 执行 clear 步骤。


model_registry = ModelRuntime()  # 创建 ModelRuntime 实例，结果存入进程共享的模型目录。


# 对话模型可附带工具绑定、流式设置或回退能力，配置仍由注册表统一管理。
def get_chat_model(  # 对话模型可附带工具绑定、流式设置或回退能力，配置仍由注册表统一管理。
    model_name: str,  # 传入模型名称。
    *,  # 后续参数只能按名称传入。
    tools: Sequence[Any] | None = None,  # 传入可绑定的工具集合。
    disable_streaming: bool = False,  # 接收参数 disable_streaming，类型由签名约束。
    with_fallback: bool = True,  # 接收参数 with_fallback，类型由签名约束。
) -> BaseChatModel | Runnable[Any, Any]:  # 使用Any作为当前表达式的输入。
    """按显式传入的 model_name 获取对话模型实例（禁止隐式回退）"""
    if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
        raise ValueError("调用 get_chat_model 时必须显式传入 model_name，禁止隐式回退到默认模型")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.get(  # 返回查找指定键并允许按默认值处理缺失。
        model_name,  # 为返回值组装当前分项。
        tools=tools,  # 提供可绑定的工具集合。
        disable_streaming=disable_streaming,  # 控制内部模型结果是否跳过流式输出。
        with_fallback=with_fallback,  # 控制模型请求失败时是否允许改用备用模型。
    )  # 结束 model_registry.get 的参数列表。


# 通过职责绑定解析当前模型 ID，调用者无需硬编码提供商名称。
def get_role_model(  # 通过职责绑定解析当前模型 ID，调用者无需硬编码提供商名称。
    role: str,  # 传入模型职责。
    *,  # 后续参数只能按名称传入。
    tools: Sequence[Any] | None = None,  # 传入可绑定的工具集合。
    disable_streaming: bool = False,  # 接收参数 disable_streaming，类型由签名约束。
    with_fallback: bool = True,  # 接收参数 with_fallback，类型由签名约束。
) -> BaseChatModel | Runnable[Any, Any]:  # 使用Any作为当前表达式的输入。
    """按显式传入的内部职能名（如 'normal' / 'router'）获取对话模型实例"""
    if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
        raise ValueError("调用 get_role_model 时必须显式传入 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.get_by_role(  # 返回读取 by_role。
        role,  # 为返回值组装当前分项。
        tools=tools,  # 提供可绑定的工具集合。
        disable_streaming=disable_streaming,  # 控制内部模型结果是否跳过流式输出。
        with_fallback=with_fallback,  # 控制模型请求失败时是否允许改用备用模型。
    )  # 结束 model_registry.get_by_role 的参数列表。


# 使用具体模型生成与索引相容的向量。
def get_embedding_model(model_name: str) -> Embeddings:  # 使用具体模型生成与索引相容的向量。
    """按显式传入的向量模型名获取 Embeddings 实例"""
    if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
        raise ValueError("调用 get_embedding_model 时必须显式传入 model_name")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.get_embedding(model_name)  # 返回读取 embedding。


# 从职责取得向量客户端，保持默认配置的解析入口一致。
def get_role_embedding(role: str) -> Embeddings:  # 从职责取得向量客户端，保持默认配置的解析入口一致。
    """按显式职能名（如 'embedding'）获取 Embeddings 实例"""
    if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
        raise ValueError("调用 get_role_embedding 时必须显式传入 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.get_embedding_by_role(role)  # 返回读取 embedding_by_role。


# 按已注册型号选择用于检索排序的客户端。
def get_reranker(model_name: str) -> DashScopeReranker:  # 按已注册型号选择用于检索排序的客户端。
    """按显式重排模型名获取 DashScopeReranker 实例"""
    if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
        raise ValueError("调用 get_reranker 时必须显式传入 model_name")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.get_reranker(model_name)  # 返回读取 reranker。


# 根据职责默认值选择重排模型。
def get_role_reranker(role: str) -> DashScopeReranker:  # 根据职责默认值选择重排模型。
    """按显式职能名（如 'rerank'）获取 DashScopeReranker 实例"""
    if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
        raise ValueError("调用 get_role_reranker 时必须显式传入 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
    return model_registry.get_reranker_by_role(role)  # 返回读取 reranker_by_role。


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
