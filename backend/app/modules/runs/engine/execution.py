# 将发送或恢复命令转换为 LangGraph 输入。会话 ID 同时用作历史查询与恢复的检查点键。

from collections.abc import AsyncGenerator, Callable
from dataclasses import dataclass, field, replace
import time
from typing import Any
from uuid import UUID

from langchain_core.messages import HumanMessage
from langgraph.graph.state import CompiledStateGraph
from langgraph.types import Command

from ..compliance_coordinator import (
    CheckpointWriteLockFactory,
    ComplianceViolationCallback,
    PostReplyComplianceCoordinator,
)
from ..events import RunEvent
from .checkpoint_writer import persist_turn_completed
from .schemas import InterruptPayload, ResumeDecision
from .serialization import extract_pending_interrupt
from .state import AgentRuntimeContext, RunContextSnapshot, WorkflowModelDefaults
from .strategies import ReviewStrategy
from .stream import GraphEventTranslator, RunExecutionSummary
from .turn_timing import latest_user_message

GRAPH_VERSION = "orchestrator-4"

RunSummaryCallback = Callable[[RunExecutionSummary], None]


@dataclass(frozen=True, slots=True)
class RunCheckpoint:
    pending_interrupt: InterruptPayload | None
    original_context: RunContextSnapshot | None
    response_branch: str | None = None


def checkpoint_config(thread_id: UUID) -> dict:
    return {"configurable": {"thread_id": str(thread_id)}}


def _extract_incoming_user_message(graph_input: Any) -> HumanMessage | None:
    if isinstance(graph_input, dict):
        return latest_user_message(graph_input.get("messages") or [])
    return None


@dataclass(frozen=True, slots=True)
class RunExecution:
    """复用同一图实例提供新消息、恢复、检查点读取与回复后合规协调。"""

    graph: CompiledStateGraph
    graph_version: str = GRAPH_VERSION
    voice_graph: CompiledStateGraph | None = field(default=None, kw_only=True)
    review_strategy: ReviewStrategy | None = field(default=None, kw_only=True)
    model_defaults: Callable[[int], WorkflowModelDefaults] | None = field(default=None, kw_only=True)
    compliance_coordinator: PostReplyComplianceCoordinator = field(
        default_factory=PostReplyComplianceCoordinator, init=False, repr=False, compare=False,
    )

    async def wait_background_reviews(self, timeout: float | None = 10.0) -> None:
        """等待在途的回复后异步合规审核任务完成（用于测试断言与进程优雅停机）。"""
        await self.compliance_coordinator.wait_all(timeout=timeout)

    async def checkpoint(self, thread_id: UUID) -> RunCheckpoint:
        snapshot = await self.graph.aget_state(checkpoint_config(thread_id))
        values = (snapshot.values or {}) if snapshot else {}
        return RunCheckpoint(
            extract_pending_interrupt(snapshot),
            values.get("run_context"),
            values.get("response_branch"),
        )

    def events(
        self,
        *,
        run_id: str,
        thread_id: UUID,
        context: AgentRuntimeContext,
        message: str | None = None,
        resume: tuple[str, ResumeDecision] | None = None,
        voice_mode: bool = False,
        on_compliance_violation: ComplianceViolationCallback | None = None,
        checkpoint_write_lock: CheckpointWriteLockFactory | None = None,
        on_summary: RunSummaryCallback | None = None,
    ) -> AsyncGenerator[RunEvent, None]:
        if resume is not None:
            interrupt_id, decision = resume
            graph_input: Any = Command(resume={interrupt_id: decision.model_dump()})
        else:
            if message is None:
                raise ValueError("新对话需要用户消息")
            if context.default_models is None and self.model_defaults is not None:
                context = replace(context, default_models=dict(self.model_defaults(context.user_id)))
            run_context: RunContextSnapshot = {"kb_ids": list(context.kb_ids), "models": dict(context.models)}
            if context.default_models is not None:
                run_context["default_models"] = dict(context.default_models)
            graph_input = {
                "messages": [HumanMessage(content=message, additional_kwargs={"turn_started_at": time.time()})],
                "run_context": run_context,
            }

        use_voice_graph = voice_mode and resume is None and self.voice_graph is not None
        target_graph = self.voice_graph if use_voice_graph else self.graph
        config = checkpoint_config(thread_id)
        translator = GraphEventTranslator(run_id=run_id, thread_id=thread_id)
        incoming_user_message = _extract_incoming_user_message(graph_input)

        async def _before_finalize(active_translator: GraphEventTranslator) -> None:
            if not active_translator.interrupted:
                await persist_turn_completed(target_graph, config)

        async def _stream() -> AsyncGenerator[RunEvent, None]:
            async for event in translator.stream(
                graph=target_graph,
                graph_input=graph_input,
                config=config,
                context=context,
                before_finalize=_before_finalize,
            ):
                yield event

            summary = translator.summary
            if on_summary is not None and summary is not None:
                on_summary(summary)

            if (
                self.review_strategy is not None
                and summary is not None
                and summary.status != "error"
                and not translator.interrupted
            ):
                self.compliance_coordinator.schedule(
                    graph=target_graph,
                    config=config,
                    summary=summary,
                    snapshot=translator.last_snapshot,
                    review_strategy=self.review_strategy,
                    context=context,
                    incoming_user_message=incoming_user_message,
                    checkpoint_write_lock=checkpoint_write_lock,
                    on_compliance_violation=on_compliance_violation,
                    voice_mode=voice_mode,
                )

        return _stream()
