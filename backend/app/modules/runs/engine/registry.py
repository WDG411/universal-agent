# 应用启动时编译并注册 Agent 入口。多个兼容入口可以引用同一个已编译主图。

from dataclasses import dataclass, field
from typing import Literal

from langgraph.checkpoint.base import BaseCheckpointSaver
from langgraph.graph.state import CompiledStateGraph

from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.core.logging import get_logger

logger = get_logger(__name__)

AgentTier = Literal["orchestrator", "specialist"]
GRAPH_VERSION = "orchestrator-1"


# 入口 ID、产品元数据与图版本的绑定；执行记录引用图版本便于追踪。
@dataclass(slots=True)
class AgentSpec:
    """对外可切换的智能体入口声明（共用统一主图，通过 RuntimeContext 控制自动路由或直达指定子工作流）"""

    agent_id: str
    name: str
    description: str
    graph: CompiledStateGraph
    tier: AgentTier = "specialist"
    capabilities: list[str] = field(default_factory=list)
    graph_version: str = GRAPH_VERSION


class AgentRegistry:
    """智能体注册中心：管理对外暴露的入口模式与对应可执行图"""

    def __init__(self) -> None:
        self._specs: dict[str, AgentSpec] = {}

    # 按入口 ID 维护运行能力，测试可以独立注册一个可控的图。
    def register(self, spec: AgentSpec) -> None:
        self._specs[spec.agent_id] = spec

    def get(self, agent_id: str) -> AgentSpec | None:
        """按显式传入的 agent_id 查询 AgentSpec"""
        if not agent_id or not agent_id.strip():
            raise ValueError("调用 AgentRegistry.get 时必须显式传入 agent_id")
        return self._specs.get(agent_id)

    def list_specs(self) -> list[AgentSpec]:
        return list(self._specs.values())


# 主图只编译一次，并把它分配给自动路由及兼容的直达入口。
def init_agent_registry(checkpointer: BaseCheckpointSaver) -> AgentRegistry:
    """构建统一主 Graph 并完成全部入口注册（供 main.py lifespan 一行获取，不在入口文件散落注册细节）"""
    main_graph = build_main_graph(checkpointer)
    registry = AgentRegistry()

    registry.register(
        AgentSpec(
            agent_id="default",
            name="通用助手",
            description="根据问题安排执行步骤，按需调用工具和检索已挂载资料。",
            tier="orchestrator",
            graph=main_graph,
            capabilities=["streaming", "router", "rag", "tools", "memory", "hitl", "review"],
        )
    )
    registry.register(
        AgentSpec(
            agent_id="task_agent",
            name="工具与任务工作流",
            description="适合技术问答与规划，按需计算、查询资料或向你确认。",
            tier="specialist",
            graph=main_graph,
            capabilities=["streaming", "rag", "tools", "memory", "hitl", "review"],
        )
    )
    registry.register(
        AgentSpec(
            agent_id="knowledge_agent",
            name="知识库检索工作流",
            description="优先参考已上传的资料，并附上引用来源。",
            tier="specialist",
            graph=main_graph,
            capabilities=["streaming", "rag", "tools", "memory", "hitl", "review"],
        )
    )

    logger.info(
        "Agent 注册中心装配完成",
        registered_agents=[
            {"agent_id": s.agent_id, "tier": s.tier, "capabilities": s.capabilities}
            for s in registry.list_specs()
        ],
    )
    return registry
