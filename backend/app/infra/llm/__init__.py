# 模型基础设施的公共入口。应用启动加载一次注册表，调用侧按明确的模型 ID 或职责取已注册客户端。

from collections.abc import Sequence
from pathlib import Path
from typing import Any

from langchain_core.embeddings import Embeddings
from langchain_core.language_models import BaseChatModel
from langchain_core.runnables import Runnable

from app.core.config import APP_ROOT

from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .registry import ModelNotFoundError, ModelRegistry
from .rerank import DashScopeReranker, RerankItem

DEFAULT_MODELS_YAML = APP_ROOT / "config" / "models.yaml"

model_registry: ModelRegistry = ModelRegistry()


# 加载配置项与提供商信息，按 eager 设置决定是否立即创建模型客户端。
def init_model_registry(
    yaml_path: Path = DEFAULT_MODELS_YAML,
    *,
    eager: bool = True,
) -> ModelRegistry:
    """在应用启动期加载 config/models.yaml，预实例化全部可用模型并输出启动日志"""
    return model_registry.load_yaml(yaml_path, eager=eager)


# 允许独立 Notebook 或测试首次使用时补齐初始化。
def _ensure_registry_loaded() -> None:
    if not model_registry.is_initialized and not model_registry.list_models():
        model_registry.load_yaml(DEFAULT_MODELS_YAML, eager=True)


# 对话模型可附带工具绑定、流式设置或回退能力，配置仍由注册表统一管理。
def get_chat_model(
    model_name: str,
    *,
    tools: Sequence[Any] | None = None,
    disable_streaming: bool = False,
    with_fallback: bool = True,
) -> BaseChatModel | Runnable[Any, Any]:
    """按显式传入的 model_name 获取对话模型实例（禁止隐式回退）"""
    if not model_name or not model_name.strip():
        raise ValueError("调用 get_chat_model 时必须显式传入 model_name，禁止隐式回退到默认模型")
    _ensure_registry_loaded()
    return model_registry.get(
        model_name,
        tools=tools,
        disable_streaming=disable_streaming,
        with_fallback=with_fallback,
    )


# 通过职责绑定解析当前模型 ID，调用者无需硬编码提供商名称。
def get_role_model(
    role: str,
    *,
    tools: Sequence[Any] | None = None,
    disable_streaming: bool = False,
    with_fallback: bool = True,
) -> BaseChatModel | Runnable[Any, Any]:
    """按显式传入的内部职能名（如 'default_chat' / 'router'）获取对话模型实例"""
    if not role or not role.strip():
        raise ValueError("调用 get_role_model 时必须显式传入 role 名称")
    _ensure_registry_loaded()
    return model_registry.get_by_role(
        role,
        tools=tools,
        disable_streaming=disable_streaming,
        with_fallback=with_fallback,
    )


# 使用具体模型生成与索引相容的向量。
def get_embedding_model(model_name: str) -> Embeddings:
    """按显式传入的向量模型名获取 Embeddings 实例"""
    if not model_name or not model_name.strip():
        raise ValueError("调用 get_embedding_model 时必须显式传入 model_name")
    _ensure_registry_loaded()
    return model_registry.get_embedding(model_name)


# 从职责取得向量客户端，保持默认配置的解析入口一致。
def get_role_embedding(role: str) -> Embeddings:
    """按显式职能名（如 'embedding'）获取 Embeddings 实例"""
    if not role or not role.strip():
        raise ValueError("调用 get_role_embedding 时必须显式传入 role 名称")
    _ensure_registry_loaded()
    return model_registry.get_embedding_by_role(role)


# 按已注册型号选择用于检索排序的客户端。
def get_reranker(model_name: str) -> DashScopeReranker:
    """按显式重排模型名获取 DashScopeReranker 实例"""
    if not model_name or not model_name.strip():
        raise ValueError("调用 get_reranker 时必须显式传入 model_name")
    _ensure_registry_loaded()
    return model_registry.get_reranker(model_name)


# 根据职责默认值选择重排模型。
def get_role_reranker(role: str) -> DashScopeReranker:
    """按显式职能名（如 'rerank'）获取 DashScopeReranker 实例"""
    if not role or not role.strip():
        raise ValueError("调用 get_role_reranker 时必须显式传入 role 名称")
    _ensure_registry_loaded()
    return model_registry.get_reranker_by_role(role)


__all__ = [
    "DEFAULT_MODELS_YAML",
    "DashScopeReranker",
    "EmbeddingSpec",
    "ModelFactory",
    "ModelNotFoundError",
    "ModelRegistry",
    "ModelSpec",
    "ProviderSpec",
    "RerankItem",
    "RerankSpec",
    "get_chat_model",
    "get_embedding_model",
    "get_reranker",
    "get_role_embedding",
    "get_role_model",
    "get_role_reranker",
    "init_model_registry",
    "model_registry",
]
