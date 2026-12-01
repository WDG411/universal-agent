# 区分运行上下文和图状态。依赖与用户范围通过上下文注入，检查点保存可恢复的纯数据。

from dataclasses import dataclass, field
from typing import NotRequired, TypedDict

from langgraph.graph import MessagesState

from app.common.knowledge import KnowledgeLookup
from app.infra.llm.roles import ModelSelections


# 当前执行可见的用户、入口、知识库范围和覆盖模型。检索回调只在运行时存在。
@dataclass(frozen=True, slots=True)
class AgentRuntimeContext:
    """主图运行期上下文（对应架构图中的 RuntimeContext：承载用户信息、入口标识与挂载的知识库）"""

    user_id: int
    agent_id: str
    kb_ids: tuple[str, ...] = ()
    models: ModelSelections = field(default_factory=dict)
    knowledge_lookup: KnowledgeLookup | None = None


# 与用户消息一起保存的配置。旧检查点允许没有 models 字段。
class RunContextSnapshot(TypedDict):
    agent_id: str
    kb_ids: list[str]
    models: NotRequired[ModelSelections]


# 主图消息与路由、审核归约状态。字段由负责的节点写入，便于继续执行。
class AgentState(MessagesState):
    """主图与子工作流共享状态（对应架构图中的 AgentState：承载历史消息与路由/审核任务状态）"""

    active_workflow: str
    previous_workflow: str
    route_reason: str
    revision_count: int
    review_passed: bool
    review_comment: str
    review_feedback_msg_id: str
    run_context: NotRequired[RunContextSnapshot]
