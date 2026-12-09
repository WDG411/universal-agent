# 将发送或恢复命令转换为 LangGraph 输入。会话 ID 同时用作历史查询与恢复的检查点键。

import asyncio
from collections.abc import AsyncGenerator, Awaitable, Callable
from dataclasses import dataclass, field, replace
import time  # 读取计时器或系统时钟。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain_core.messages import HumanMessage  # 识别或构造用户消息。
from langgraph.graph.state import CompiledStateGraph  # 引入 CompiledStateGraph，供下文使用。
from langgraph.types import Command  # 返回状态更新、图跳转或恢复指令。

from ..events import RunEvent  # 引入 RunEvent，供下文使用。
from .schemas import InterruptPayload, ResumeDecision  # 引入供本文件共用的 InterruptPayload、ResumeDecision。
from .serialization import extract_pending_interrupt  # 从持久状态中提取未决的人机交互。
from .state import AgentRuntimeContext, RunContextSnapshot, WorkflowModelDefaults
from .strategies import ReviewStrategy
from .stream import CheckpointWriteLockFactory, ComplianceViolationCallback, GraphStreamTranslator

# 版本标注统一主图的实现，执行尝试用它区分不同部署版本。
GRAPH_VERSION = "orchestrator-4"


# 向应用服务提供判断是否可发送或恢复所需的最小快照。
@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RunCheckpoint:
    pending_interrupt: InterruptPayload | None
    original_context: RunContextSnapshot | None
    response_branch: str | None = None


# 统一生成已有检查点键，避免历史查询和继续执行使用不同的命名规则。
def checkpoint_config(thread_id: UUID) -> dict:  # 统一生成已有检查点键，避免历史查询和继续执行使用不同的命名规则。
    # 数据库 UUID 统一转成带连字符的字符串，历史和恢复复用同一个检查点键。
    return {"configurable": {"thread_id": str(thread_id)}}  # 返回键值映射。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RunExecution:  # 复用同一图实例提供新消息、恢复和检查点读取。
    graph: CompiledStateGraph  # 声明已编译主图的类型约束。
    graph_version: str = GRAPH_VERSION  # 设置执行图版本并声明其类型。
    voice_graph: CompiledStateGraph | None = field(default=None, kw_only=True)
    review_strategy: ReviewStrategy | None = field(default=None, kw_only=True)
    model_defaults: Callable[[int], WorkflowModelDefaults] | None = field(default=None, kw_only=True)
    _background_reviews: set[asyncio.Task[None]] = field(
        default_factory=set, init=False, repr=False, compare=False,
    )

    def _spawn_background_review(self, coro: Awaitable[None]) -> asyncio.Task[None]:
        task: asyncio.Task[None] = asyncio.create_task(coro)
        self._background_reviews.add(task)
        task.add_done_callback(self._background_reviews.discard)
        return task

    async def wait_background_reviews(self, timeout: float | None = 10.0) -> None:
        """等待在途的回复后异步合规审核任务完成（用于测试断言与进程优雅停机）。"""
        pending = tuple(self._background_reviews)
        if not pending:
            return
        if timeout is None:
            await asyncio.gather(*pending, return_exceptions=True)
            return
        await asyncio.wait(pending, timeout=timeout)

    # 只提取未决中断与原始配置，业务层无需读取 LangGraph 内部状态对象。
    async def checkpoint(self, thread_id: UUID) -> RunCheckpoint:  # 只提取未决中断与原始配置，业务层无需读取 LangGraph 内部状态对象。
        # 恢复前查询持久化图状态。未决中断不能通过上一次 SSE 是否断开来推断。
        snapshot = await self.graph.aget_state(checkpoint_config(thread_id))  # 等待aget_state 的结果，结果存入snapshot。
        values = (snapshot.values or {}) if snapshot else {}  # 按当前条件为values选择对应值。
        return RunCheckpoint(extract_pending_interrupt(snapshot), values.get("run_context"), values.get("response_branch"))  # 返回创建 RunCheckpoint 实例。

    # 新轮次记录用户消息和配置，恢复时按中断 ID 构造 Command。两条路径共用同一个翻译器。
    def events(  # 新轮次记录用户消息和配置，恢复时按中断 ID 构造 Command。两条路径共用同一个翻译器。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        run_id: str,  # 传入执行尝试 ID。
        thread_id: UUID,  # 传入会话 ID。
        context: AgentRuntimeContext,  # 传入运行上下文。
        message: str | None = None,  # 传入消息正文。
        resume: tuple[str, ResumeDecision] | None = None,  # 传入用于继续执行的人工决定。
        voice_mode: bool = False,  # 语音模式：路由至独立低延迟 voice_graph。
        on_compliance_violation: ComplianceViolationCallback | None = None,
        checkpoint_write_lock: CheckpointWriteLockFactory | None = None,
    ) -> AsyncGenerator[RunEvent, None]:  # 使用固定值明确本项参数。
        if resume is not None:  # 仅当条件成立时执行：用于继续执行的人工决定不指向空值。
            # 每张 HITL 卡片带精确的中断 ID，归约器可以在同轮中恢复其中一个任务。
            interrupt_id, decision = resume  # 设置(interrupt_id, decision)。
            # 用 ID 到决策的映射构造恢复命令，LangGraph 负责把它派发给等待的任务。
            graph_input = Command(resume={interrupt_id: decision.model_dump()})  # 创建 Command 实例，结果存入graph_input。
        else:  # 处理前述条件未命中的分支。
            if message is None:  # 仅当条件成立时执行：消息正文指向空值。
                raise ValueError("新对话需要用户消息")  # 抛出创建 ValueError 实例，交由上层处理。
            if context.default_models is None and self.model_defaults is not None:
                context = replace(context, default_models=dict(self.model_defaults(context.user_id)))
            run_context: RunContextSnapshot = {"kb_ids": list(context.kb_ids), "models": dict(context.models)}
            if context.default_models is not None:
                run_context["default_models"] = dict(context.default_models)
            graph_input = {  # 设置graph_input。
                "messages": [HumanMessage(content=message, additional_kwargs={"turn_started_at": time.time()})],  # 提供正文内容。
                "run_context": run_context,
            }  # 结束当前键值映射。
        # 每次发送或恢复建立自己的事件翻译器与回复后异步合规审核调度。
        use_voice_graph = voice_mode and resume is None and self.voice_graph is not None
        target_graph = self.voice_graph if use_voice_graph else self.graph
        translator = GraphStreamTranslator(
            run_id=run_id,
            thread_id=thread_id,
            review_strategy=self.review_strategy,
            on_compliance_violation=on_compliance_violation,
            checkpoint_write_lock=checkpoint_write_lock,
            spawn_background_task=self._spawn_background_review,
        )
        return translator.stream(
            graph=target_graph, graph_input=graph_input, config=checkpoint_config(thread_id), context=context,
        )
