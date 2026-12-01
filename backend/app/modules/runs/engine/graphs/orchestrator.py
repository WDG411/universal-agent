# 编译应用使用的主图。路由选择子图，所有工作流进入审核，主图统一持有持久化检查点。

from langgraph.checkpoint.base import BaseCheckpointSaver
from langgraph.constants import START
from langgraph.graph import StateGraph
from langgraph.graph.state import CompiledStateGraph

from app.modules.runs.engine.reviewer import OutputReviewer
from app.modules.runs.engine.router import IntentRouter
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState

from .workflows import (
    build_chitchat_workflow,
    build_knowledge_workflow,
    build_task_workflow,
    fallback_node,
)


# 节点名也是检查点恢复读写的一部分。保存旧任务时应在迁移方案中考虑节点改名。
def build_main_graph(checkpointer: BaseCheckpointSaver) -> CompiledStateGraph:
    """装配统一主 Graph：
    START -> route_node -> [task_agent | knowledge_agent | chitchat | fallback] -> review_node -> END
    """
    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)

    # 先注册所有合法目标节点。运行时路由函数通过 Command 指定衔接的目标。
    builder.add_node("route_node", IntentRouter())
    builder.add_node("task_agent", build_task_workflow())
    builder.add_node("knowledge_agent", build_knowledge_workflow())
    builder.add_node("chitchat", build_chitchat_workflow())
    builder.add_node("fallback", fallback_node)
    builder.add_node("review_node", OutputReviewer(max_revisions=1))

    # 主图入口始终在路由，并为每个业务分支统一接入审核。
    builder.add_edge(START, "route_node")
    for workflow_name in ("task_agent", "knowledge_agent", "chitchat", "fallback"):
        builder.add_edge(workflow_name, "review_node")

    return builder.compile(checkpointer=checkpointer)
