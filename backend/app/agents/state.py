from dataclasses import dataclass, field
from typing import NotRequired, TypedDict

from langgraph.graph import MessagesState

from app.infra.llm.roles import ModelSelections


@dataclass(frozen=True, slots=True)
class AgentRuntimeContext:
    """主图运行期上下文（对应架构图中的 RuntimeContext：承载用户信息、入口标识与挂载的知识库）"""

    user_id: int
    agent_id: str
    kb_ids: tuple[str, ...] = ()
    models: ModelSelections = field(default_factory=dict)


class RunContextSnapshot(TypedDict):
    agent_id: str
    kb_ids: list[str]
    models: NotRequired[ModelSelections]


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
