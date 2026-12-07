# 请求候选项和设置后台共用模型职责定义，具体模型绑定从数据库读取。

from dataclasses import dataclass  # 引入 dataclass，供下文使用。
from typing import Literal  # 引入 Literal，供下文使用。

from app.infra.llm.registry import ModelRegistry  # 引入 model_registry，供下文使用。

ModelRole = Literal["router", "chitchat", "normal", "reviewer", "query_expansion", "embedding", "rerank"]  # 设置ModelRole。
CatalogRole = ModelRole | Literal["chunking_advisor", "document_repair"]  # 设置CatalogRole。
ModelSelections = dict[ModelRole, str]  # 设置ModelSelections。
ModelKind = Literal["chat", "embedding", "rerank"]  # 设置ModelKind。
ModelRoleGroup = Literal["graph", "knowledge"]  # 设置ModelRoleGroup。

# 离线入库与策略建议职责仅在模型控制台统一绑定，不暴露在对话输入框下拉中。
_CATALOG_ONLY_ROLES: frozenset[str] = frozenset({"chunking_advisor", "document_repair"})


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RoleSpec:  # 定义 RoleSpec 的数据结构与行为。
    label: str  # 声明label的类型约束。
    kind: ModelKind  # 声明类型标识的类型约束。
    group: ModelRoleGroup  # 声明group的类型约束。


# 定义职责展示顺序及模型类型，模型 ID 由管理员独立设置。
ROLE_SPECS: dict[CatalogRole, RoleSpec] = {  # 设置ROLE_SPECS并声明其类型。
    "router": RoleSpec("意图", "chat", "graph"),  # 将router加入当前映射。
    "chitchat": RoleSpec("闲聊", "chat", "graph"),  # 将chitchat加入当前映射。
    "normal": RoleSpec("正常", "chat", "graph"),  # 将normal加入当前映射。
    "reviewer": RoleSpec("审核", "chat", "graph"),  # 将reviewer加入当前映射。
    "query_expansion": RoleSpec("检索查询扩展", "chat", "knowledge"),  # 将query_expansion加入当前映射。
    "embedding": RoleSpec("检索向量", "embedding", "knowledge"),  # 将embedding加入当前映射。
    "rerank": RoleSpec("检索重排", "rerank", "knowledge"),  # 将rerank加入当前映射。
    "document_repair": RoleSpec("解析修复优化", "chat", "knowledge"),  # 将document_repair加入当前映射。
    "chunking_advisor": RoleSpec("分块策略建议", "chat", "knowledge"),  # 将chunking_advisor加入当前映射。
}  # 结束当前键值映射。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class ModelRoleOptions:  # 定义 ModelRoleOptions 的数据结构与行为。
    role: ModelRole  # 声明模型职责的类型约束。
    label: str  # 声明label的类型约束。
    kind: ModelKind  # 声明类型标识的类型约束。
    group: ModelRoleGroup  # 声明group的类型约束。
    default_model: str  # 声明default_model的类型约束。
    models: list[str]  # 声明models的类型约束。


def list_model_role_options(catalog: ModelRegistry) -> list[ModelRoleOptions]:  # 声明 list_model_role_options 入口，具体输入和返回值由签名约束。
    # 候选项只含已加载的同类型模型，离线知识库入库职责仅在设置页管理。
    bindings = catalog.list_roles()  # list_roles 的结果，结果存入bindings。
    pools = {  # 设置pools。
        "chat": catalog.list_models(),  # 将chat加入当前映射。
        "embedding": catalog.list_embeddings(),  # 将embedding加入当前映射。
        "rerank": catalog.list_rerankers(),  # 将rerank加入当前映射。
    }  # 结束当前键值映射。
    return [  # 返回逐项生成的列表。
        ModelRoleOptions(  # 为返回值组装当前分项。
            role=role,  # type: ignore[arg-type]
            label=spec.label,  # 为调用传入 label。
            kind=spec.kind,  # 提供类型标识。
            group=spec.group,  # 为调用传入 group。
            default_model=bindings.get(role, ""),  # 为调用传入 default_model。
            models=pools[spec.kind],  # 为调用传入 models。
        )  # 结束 ModelRoleOptions 的参数列表。
        for role, spec in ROLE_SPECS.items()  # 持续消费当前序列的元素。
        if role not in _CATALOG_ONLY_ROLES  # 为当前结果应用过滤条件。
    ]  # 结束参数声明，进入函数体。
