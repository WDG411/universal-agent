# 主图统一持有会话检查点。两条回复分支直接流式输出并结束，合规审核由流适配器并行旁路执行。

from langgraph.checkpoint.base import BaseCheckpointSaver  # 引入 BaseCheckpointSaver，供下文使用。
from langgraph.constants import END, START  # 引入 END、START，供下文使用。
from langgraph.graph import StateGraph  # 声明 LangGraph 的状态与节点拓扑。
from langgraph.graph.state import CompiledStateGraph  # 引入 CompiledStateGraph，供下文使用。

from app.modules.runs.engine.router import IntentRouter  # 引入 IntentRouter，供下文使用。
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState  # 引入供本文件共用的 AgentRuntimeContext、AgentState。
from app.modules.runs.engine.strategies import WorkflowStrategies

from .workflows import build_chitchat_workflow, build_normal_workflow  # 构建无工具的闲聊分支，并构建完整工具分支。


def build_main_graph(
    checkpointer: BaseCheckpointSaver,
    *,
    strategies: WorkflowStrategies,
) -> CompiledStateGraph:
    """START → 意图 → 闲聊或正常 → END（合规审核在流式输出期间并行旁路执行）。"""
    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)  # 创建 StateGraph 实例，结果存入builder。

    # 意图以 Command 指定回复分支；回复分支直接流式输出给前端并结束，不再串行等待审核节点。
    builder.add_node("route_node", IntentRouter(strategies.intent))
    builder.add_node("chitchat", build_chitchat_workflow(strategies.reply_model))
    builder.add_node("normal", build_normal_workflow(strategies.reply_model))

    builder.add_edge(START, "route_node")  # 登记图节点之间的执行边。
    builder.add_edge("chitchat", END)  # 闲聊分支直出后直接结束。
    builder.add_edge("normal", END)  # 正常分支直出后直接结束。
    return builder.compile(checkpointer=checkpointer)  # 返回编译图并配置持久化。
