# 将不同模态的模型映射到可配置职责。模型目录与执行校验使用相同的候选范围。

from dataclasses import dataclass
from typing import Literal

from app.infra.llm import model_registry

ModelRole = Literal["router", "default_chat", "reviewer", "title", "query_expansion", "embedding", "rerank"]
ModelSelections = dict[ModelRole, str]
ModelKind = Literal["chat", "embedding", "rerank"]


@dataclass(frozen=True, slots=True)
class ModelRoleOptions:
    role: ModelRole
    label: str
    kind: ModelKind
    default_model: str
    models: list[str]


# 读取已加载模型和职责绑定，组装可供前端展示的默认项与可选项。
def list_model_role_options() -> list[ModelRoleOptions]:
    bindings = model_registry.list_roles()
    pools = {
        "chat": model_registry.list_models(),
        "embedding": model_registry.list_embeddings(),
        "rerank": model_registry.list_rerankers(),
    }
    roles: tuple[tuple[ModelRole, str, ModelKind, str], ...] = (
        ("router", "意图路由", "chat", "router"),
        ("default_chat", "对话与工具调用", "chat", "default_chat"),
        ("reviewer", "回答审核", "chat", "router"),
        ("title", "会话标题", "chat", "router"),
        ("query_expansion", "检索查询扩展", "chat", "router"),
        ("embedding", "检索向量", "embedding", "embedding"),
        ("rerank", "检索重排", "rerank", "rerank"),
    )
    return [
        ModelRoleOptions(role, label, kind, bindings.get(role) or bindings.get(fallback, ""), pools[kind])
        for role, label, kind, fallback in roles
    ]


# 回退到既有集合使用的绑定。旧数据缺少索引模型标记时需要保持向量空间一致。
def legacy_embedding_model() -> str:
    return model_registry.list_roles().get("legacy_embedding") or model_registry.resolve_role("embedding")


# 允许结构化任务使用独立配置；缺少该职责绑定时沿用路由模型。
def structured_chat_role(role: ModelRole) -> str:
    return role if role in model_registry.list_roles() else "router"
