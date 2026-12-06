# 区分运行上下文和图状态。依赖与用户范围通过上下文注入，检查点保存可恢复的纯数据。

from dataclasses import dataclass, field  # 引入供本文件共用的 dataclass、field。
from typing import Literal, NotRequired, TypedDict

from langgraph.graph import MessagesState  # 引入 MessagesState，供下文使用。

from app.common.knowledge import KnowledgeLookup  # 引入 KnowledgeLookup，供下文使用。
from app.infra.llm.roles import ModelSelections  # 引入 ModelSelections，供下文使用。

from .schemas import ResponseBranch  # 引入 ResponseBranch，供下文使用。


WorkflowModelRole = Literal["router", "chitchat", "normal", "reviewer"]
WorkflowModelDefaults = dict[WorkflowModelRole, str]


@dataclass(frozen=True, slots=True)
class ModelSelection:
    model_id: str | None = None
    is_override: bool = False
    user_id: int | None = None


# 当前执行可见的用户、知识库范围和覆盖模型。检索回调只在运行时存在。
@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class AgentRuntimeContext:  # 注入本轮用户范围、知识检索、模型覆盖与系统提示词覆盖信息。
    """主图运行期上下文（对应架构图中的 RuntimeContext：承载用户信息与挂载的知识库）"""

    user_id: int  # 声明账户 ID的类型约束。
    kb_ids: tuple[str, ...] = ()  # 设置知识库 ID 列表并声明其类型。
    models: ModelSelections = field(default_factory=dict)  # 为models调用 field 处理当前值。
    knowledge_lookup: KnowledgeLookup | None = None  # 设置运行时注入的知识库查询能力并声明其类型。
    # 应用层仅在发送且标题来源为默认值时请求自动命名。
    needs_title: bool = False  # 设置是否需要自动命名会话并声明其类型。
    default_models: WorkflowModelDefaults | None = None
    # 控制台配置的系统提示词覆盖（按 key 映射，未配置时回落到代码内置默认值）。
    system_prompts: dict[str, str] = field(default_factory=dict)

    def model_for(self, role: WorkflowModelRole) -> ModelSelection:
        if model_id := self.models.get(role):
            return ModelSelection(model_id, is_override=True, user_id=self.user_id)
        return ModelSelection(self.default_models.get(role) if self.default_models is not None else None, user_id=self.user_id)

    def prompt_for(self, key: str, default: str) -> str:
        custom = self.system_prompts.get(key)
        if custom is None:
            return default
        return custom.strip() or default


# 与用户消息一起保存的配置。旧检查点允许没有 models 字段。
class RunContextSnapshot(TypedDict):  # 与用户消息一起保存的配置。旧检查点允许没有 models 字段。
    kb_ids: list[str]  # 声明知识库 ID 列表的类型约束。
    models: NotRequired[ModelSelections]  # 声明models的类型约束。
    default_models: NotRequired[WorkflowModelDefaults]


# 主图消息与路由、审核归约状态。字段由负责的节点写入，便于继续执行。
class AgentState(MessagesState):  # 保存图消息、回复分支、审核与原轮次配置。
    """主图保存消息、当轮回复分支以及合规审核状态。"""

    response_branch: ResponseBranch  # 声明response_branch的类型约束。
    # 只在意图节点的当轮更新中使用，下一轮意图识别会重新赋值。
    suggested_title: str  # 声明suggested_title的类型约束。
    revision_count: int  # 兼容历史检查点字段（单次合规审核模式下固定为 0）。
    review_passed: bool  # 声明review_passed的类型约束。
    review_comment: str  # 声明review_comment的类型约束。
    review_violated_rules: NotRequired[list[str]]  # 记录本轮触发的违规规则条目列表。
    review_feedback_msg_id: str  # 兼容历史检查点字段（单次合规审核模式下留空）。
    run_context: NotRequired[RunContextSnapshot]  # 声明run_context的类型约束。
