# 将发送或恢复命令转换为 LangGraph 输入。保留会话 ID 作为检查点键，使已挂起的任务继续兼容。

from collections.abc import AsyncGenerator
from dataclasses import dataclass
import time
from uuid import UUID

from langchain_core.messages import HumanMessage
from langgraph.graph.state import CompiledStateGraph
from langgraph.types import Command

from ..events import RunEvent
from ..exceptions import AgentNotFoundError
from .registry import GRAPH_VERSION, AgentRegistry
from .schemas import InterruptPayload, ResumeDecision
from .serialization import extract_pending_interrupt
from .state import AgentRuntimeContext, RunContextSnapshot
from .stream import GraphStreamTranslator


# 向应用服务提供判断是否可发送或恢复所需的最小快照。
@dataclass(frozen=True, slots=True)
class RunCheckpoint:
    pending_interrupt: InterruptPayload | None
    original_context: RunContextSnapshot | None


# 统一生成已有检查点键，避免历史查询和继续执行使用不同的命名规则。
def checkpoint_config(thread_id: UUID) -> dict:
    return {"configurable": {"thread_id": str(thread_id)}}


@dataclass(frozen=True, slots=True)
class RunExecution:
    graph: CompiledStateGraph
    agent_id: str
    graph_version: str = GRAPH_VERSION

    # 客户端入口 ID 在注册表解析。图和版本绑定在一起，供本次执行选择实现及记录日志。
    @classmethod
    def select(cls, registry: AgentRegistry, agent_id: str) -> "RunExecution":
        spec = registry.get(agent_id)
        if spec is None:
            raise AgentNotFoundError()
        return cls(spec.graph, agent_id, spec.graph_version)

    # 只提取未决中断与原始配置，业务层无需读取 LangGraph 内部状态对象。
    async def checkpoint(self, thread_id: UUID) -> RunCheckpoint:
        snapshot = await self.graph.aget_state(checkpoint_config(thread_id))
        values = (snapshot.values or {}) if snapshot else {}
        return RunCheckpoint(extract_pending_interrupt(snapshot), values.get("run_context"))

    # 新轮次记录用户消息和配置，恢复时按中断 ID 构造 Command。两条路径共用同一个翻译器。
    def events(
        self,
        *,
        run_id: str,
        thread_id: UUID,
        context: AgentRuntimeContext,
        message: str | None = None,
        resume: tuple[str, ResumeDecision] | None = None,
    ) -> AsyncGenerator[RunEvent, None]:
        if resume is not None:
            interrupt_id, decision = resume
            graph_input = Command(resume={interrupt_id: decision.model_dump()})
        else:
            if message is None:
                raise ValueError("新对话需要用户消息")
            graph_input = {
                "messages": [HumanMessage(content=message, additional_kwargs={"turn_started_at": time.time()})],
                "run_context": {
                    "agent_id": context.agent_id,
                    "kb_ids": list(context.kb_ids),
                    "models": context.models,
                },
            }
        translator = GraphStreamTranslator(run_id=run_id, thread_id=thread_id, agent_id=self.agent_id)
        return translator.stream(
            graph=self.graph, graph_input=graph_input, config=checkpoint_config(thread_id), context=context,
        )
