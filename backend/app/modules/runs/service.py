# 对话应用服务负责命令校验、执行权、首轮标题和执行记录。LangGraph 对象与 SSE 编码分别位于引擎和 HTTP 层。

import asyncio
from collections.abc import AsyncGenerator
from contextlib import aclosing, asynccontextmanager
from uuid import UUID, uuid4

from anyio import move_on_after

from app.common.knowledge import KnowledgeLookup
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.llm.roles import list_model_role_options
from app.modules.conversations.models import ChatThread
from app.modules.conversations.service import ChatThreadService
from app.modules.knowledge.retrieval.repository import ParentChunkRepository

from .concurrency import RunGate
from .engine.execution import RunExecution
from .engine.registry import AgentRegistry
from .engine.state import AgentRuntimeContext
from .engine.title import generate_thread_title
from .events import RunEvent
from .exceptions import (
    InterruptMismatchError,
    NoPendingInterruptError,
    ThreadInterruptedError,
)
from .schemas import ChatResumeRequest, ChatStreamRequest
from .repository import RunAttemptRepository, RunAttemptStatus

logger = get_logger(__name__)


class ChatService:
    """对话执行应用服务：负责状态冲突校验、防并发锁、并发起标题以及驱动图流式执行"""

    def __init__(
        self,
        thread_service: ChatThreadService,
        registry: AgentRegistry,
        gate: RunGate,
        knowledge_lookup: KnowledgeLookup | None = None,
        attempts: RunAttemptRepository | None = None,
    ) -> None:
        self.thread_service = thread_service
        self.registry = registry
        self.gate = gate
        self.knowledge_lookup = knowledge_lookup
        self.attempts = attempts

    # 模型目录决定每种职责允许的模型。向量模型覆盖还必须与挂载知识库使用的索引兼容。
    @staticmethod
    async def _validate_model_selections(user_id: int, request: ChatStreamRequest) -> None:
        if not request.models:
            return
        options = {item.role: item.models for item in list_model_role_options()}
        for role, model in request.models.items():
            if model not in options[role]:
                raise ApplicationError(
                    f"模型 {model!r} 不适用于职责 {role}", code="INVALID_ROLE_MODEL", status_code=422,
                )
        embedding = request.models.get("embedding")
        if embedding and request.kb_ids:
            indexes = await ParentChunkRepository.fetch_scoped_configs(user_id, request.kb_ids)
            if any(index.embedding_model != embedding for index in indexes):
                raise ConflictError(
                    "所选向量模型与挂载知识库的索引不兼容", code="EMBEDDING_INDEX_CONFLICT",
                )

    # 先确认会话归属并预留执行权，再读取检查点。这样并发请求不会基于同一份挂起状态同时恢复。
    @asynccontextmanager
    async def prepare_run(
        self, user_id: int, request: ChatStreamRequest | ChatResumeRequest,
    ) -> AsyncGenerator[tuple[RunExecution, ChatThread, ChatStreamRequest | ChatResumeRequest], None]:
        """在开流前校验状态，由请求生命周期持有会话执行权。"""
        thread = await self.thread_service.require_owned(user_id, request.thread_id)
        execution = RunExecution.select(self.registry, request.agent_id)
        with self.gate.reserve(thread.id):
            checkpoint = await execution.checkpoint(thread.id)
            pending = checkpoint.pending_interrupt
            if isinstance(request, ChatResumeRequest):
                if pending is None:
                    raise NoPendingInterruptError()
                if pending.interrupt_id != request.interrupt_id:
                    raise InterruptMismatchError()
                original_context = checkpoint.original_context
                # 恢复时以检查点中保存的入口、挂载范围和模型选择为准。
                if original_context:
                    request = request.model_copy(update={
                        "agent_id": original_context["agent_id"],
                        "kb_ids": [UUID(kb_id) for kb_id in original_context["kb_ids"]],
                    })
                    request._models = original_context.get("models", {})
                    execution = RunExecution.select(self.registry, request.agent_id)
            elif pending is not None:
                raise ThreadInterruptedError()
            else:
                await self._validate_model_selections(user_id, request)

            await self.thread_service.touch_thread(thread)
            yield execution, thread, request

    # 生成标题与图执行并行。存储层只在标题仍是默认值时写入，保护用户手动重命名。
    async def _auto_rename_thread(
        self, user_id: int, thread_id: UUID, user_message: str, model_name: str | None = None,
    ) -> str | None:
        """后台并发执行：调用标题生成模块，并通过 ChatThreadService 原子条件写回标题"""
        try:
            title = await generate_thread_title(user_message, model_name=model_name)
            if title:
                updated = await self.thread_service.apply_auto_title(user_id, thread_id, title)
                logger.info(
                    "会话自动命名写库结果",
                    thread_id=str(thread_id),
                    title=title,
                    applied=updated,
                )
                if updated:
                    return title
        except Exception:  # noqa: BLE001
            logger.warning("会话自动重命名任务异常", thread_id=str(thread_id), exc_info=True)
        return None

    # 为一次发送或恢复创建执行尝试。正常结束取 done 的状态，连接提前退出时以取消作为默认收尾。
    async def stream_run(
        self,
        execution: RunExecution,
        thread: ChatThread,
        request: ChatStreamRequest | ChatResumeRequest,
    ) -> AsyncGenerator[RunEvent, None]:
        run_id = uuid4()
        status: RunAttemptStatus = "cancelled"
        recorded = False
        try:
            if self.attempts is not None:
                await self.attempts.start(
                    run_id, thread.id, agent_id=request.agent_id, graph_version=execution.graph_version,
                    operation="resume" if isinstance(request, ChatResumeRequest) else "start",
                )
            async with aclosing(self._stream_events(run_id.hex, execution, thread, request)) as events:
                async for event in events:
                    if event.event == "done":
                        status = event.data["status"]
                        recorded = await self._finish_attempt(run_id, status)
                    yield event
        except Exception:
            status = "error"
            raise
        finally:
            if not recorded:
                await self._finish_attempt(run_id, status)

    # 在有限时间的屏蔽取消区间里写回终态，避免断连直接打断清理；超时保留日志定位。
    async def _finish_attempt(self, run_id: UUID, status: RunAttemptStatus) -> bool:
        if self.attempts is None:
            return True
        try:
            with move_on_after(3, shield=True) as deadline:
                await self.attempts.finish(run_id, status)
            if not deadline.cancel_called:
                return True
            logger.warning("保存对话执行终态超时", run_id=str(run_id))
        except Exception:
            logger.warning("保存对话执行终态失败", run_id=str(run_id), exc_info=True)
        return False

    # 组装当轮运行上下文，并把标题事件合并进同一个公开事件序列。
    async def _stream_events(
        self,
        run_id: str,
        execution: RunExecution,
        thread: ChatThread,
        request: ChatStreamRequest | ChatResumeRequest,
    ) -> AsyncGenerator[RunEvent, None]:
        title_task: asyncio.Task[str | None] | None = None
        kb_ids = tuple(str(kid) for kid in request.kb_ids)
        message = None
        resume = None
        if isinstance(request, ChatStreamRequest):
            message = request.message
            if thread.title_source == "default":
                title_task = asyncio.create_task(
                    self._auto_rename_thread(thread.user_id, thread.id, message, request.models.get("title"))
                )
        else:
            resume = (request.interrupt_id, request.decision)

        events = execution.events(
            message=message,
            resume=resume,
            context=AgentRuntimeContext(
                user_id=thread.user_id,
                agent_id=request.agent_id,
                kb_ids=kb_ids,
                models=request.models,
                knowledge_lookup=self.knowledge_lookup,
            ),
            run_id=run_id,
            thread_id=thread.id,
        )
        if title_task is None:
            async with aclosing(events):
                async for event in events:
                    yield event
            return

        # 有界队列限制慢客户端造成的内存膨胀，也为两个事件发布协程提供共同出口。
        outgoing: asyncio.Queue[RunEvent | None] = asyncio.Queue(maxsize=8)
        started = asyncio.Event()

        # 标题任务完成后等待 run_start 已发布，保证首个执行事件仍是 run_start。
        async def publish_title() -> None:
            title = await title_task
            await started.wait()
            if title:
                await outgoing.put(RunEvent("thread_title", {
                    "run_id": run_id, "thread_id": str(thread.id), "title": title,
                }))

        title_publisher = asyncio.create_task(publish_title())

        # 按图事件顺序写入有界队列；done 发布前同步尚在写入的标题消息。
        async def publish_graph() -> None:
            try:
                async with aclosing(events):
                    async for event in events:
                        if event.event == "done":
                            await title_publisher
                        await outgoing.put(event)
                        if event.event == "run_start":
                            started.set()
            except Exception:
                await outgoing.put(None)
                raise
            await outgoing.put(None)

        graph_publisher = asyncio.create_task(publish_graph())
        try:
            while (event := await outgoing.get()) is not None:
                yield event
            await graph_publisher
        finally:
            title_task.cancel()
            title_publisher.cancel()
            graph_publisher.cancel()
            # 退出时回收双方的异步任务，消费取消结果以免后台任务悬挂。
            await asyncio.gather(title_task, title_publisher, graph_publisher, return_exceptions=True)
