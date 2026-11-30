from langgraph.checkpoint.base import BaseCheckpointSaver
from langgraph.constants import START
from langgraph.graph import StateGraph
from langgraph.graph.state import CompiledStateGraph

from app.agents.reviewer import OutputReviewer
from app.agents.router import IntentRouter
from app.agents.state import AgentRuntimeContext, AgentState

from .workflows import (
    build_chitchat_workflow,
    build_knowledge_workflow,
    build_task_workflow,
    fallback_node,
)


def build_main_graph(checkpointer: BaseCheckpointSaver) -> CompiledStateGraph:
    """装配统一主 Graph：
    START -> route_node -> [task_agent | knowledge_agent | chitchat | fallback] -> review_node -> END
    """
    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)

    builder.add_node("route_node", IntentRouter())
    builder.add_node("task_agent", build_task_workflow())
    builder.add_node("knowledge_agent", build_knowledge_workflow())
    builder.add_node("chitchat", build_chitchat_workflow())
    builder.add_node("fallback", fallback_node)
    builder.add_node("review_node", OutputReviewer(max_revisions=1))

    builder.add_edge(START, "route_node")
    for workflow_name in ("task_agent", "knowledge_agent", "chitchat", "fallback"):
        builder.add_edge(workflow_name, "review_node")

    return builder.compile(checkpointer=checkpointer)
