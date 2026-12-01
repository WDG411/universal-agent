import asyncio
from collections.abc import AsyncGenerator
from contextlib import aclosing, asynccontextmanager
import time
from uuid import UUID, uuid4

from fastapi.sse import ServerSentEvent
from langchain_core.messages import HumanMessage
from langgraph.graph.state import CompiledStateGraph
from langgraph.types import Command

from app.agents.registry import AgentRegistry
from app.agents.serialization import extract_pending_interrupt
from app.agents.state import AgentRuntimeContext
from app.agents.title import generate_thread_title
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.llm.roles import list_model_role_options
from app.modules.chat_thread.models import ChatThread
from app.modules.chat_thread.service import ChatThreadService
from app.rag.repository import ParentChunkRepository

from .exceptions import (
    AgentNotFoundError,
    InterruptMismatchError,
    NoPendingInterruptError,
    ThreadBusyError,
    ThreadInterruptedError,
)
from .schemas import ChatResumeRequest, ChatStreamRequest
from .translator import make_sse, translate_graph_stream

logger = get_logger(__name__)


class ChatService:
    """对话执行应用服务：负责状态冲突校验、防并发锁、并发起标题以及驱动图流式执行"""

    def __init__(
        self,
        thread_service: ChatThreadService,
        registry: AgentRegistry,
        active_threads: set[UUID],
    ) -> None:
        self.thread_service = thread_service
        self.registry = registry
        self.active_threads = active_threads

    def _resolve_graph(self, agent_id: str) -> CompiledStateGraph:
        """根据显式传入的 agent_id 查找已编译状态图，不存在则抛出 404"""
        spec = self.registry.get(agent_id)
        if spec is None:
            raise AgentNotFoundError()
        return spec.graph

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

    @asynccontextmanager
    async def prepare_run(
        self, user_id: int, request: ChatStreamRequest | ChatResumeRequest,
    ) -> AsyncGenerator[tuple[CompiledStateGraph, ChatThread, ChatStreamRequest | ChatResumeRequest], None]:
        """在开流前校验状态，由请求生命周期持有会话执行权。"""
        thread = await self.thread_service.require_owned(user_id, request.thread_id)
        graph = self._resolve_graph(request.agent_id)
        if thread.id in self.active_threads:
            raise ThreadBusyError()
        self.active_threads.add(thread.id)
        try:
            snapshot = await graph.aget_state({"configurable": {"thread_id": str(thread.id)}})
            pending = extract_pending_interrupt(snapshot)
            if isinstance(request, ChatResumeRequest):
                if pending is None:
                    raise NoPendingInterruptError()
                if pending.interrupt_id != request.interrupt_id:
                    raise InterruptMismatchError()
                original_context = (snapshot.values or {}).get("run_context")
                if original_context:
                    request = request.model_copy(update={
                        "agent_id": original_context["agent_id"],
                        "kb_ids": [UUID(kb_id) for kb_id in original_context["kb_ids"]],
                    })
                    request._models = original_context.get("models", {})
                    graph = self._resolve_graph(request.agent_id)
            elif pending is not None:
                raise ThreadInterruptedError()
            else:
                await self._validate_model_selections(user_id, request)

            await self.thread_service.touch_thread(thread)
            yield graph, thread, request
        finally:
            self.active_threads.discard(thread.id)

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

    async def stream_run(
        self,
        graph: CompiledStateGraph,
        thread: ChatThread,
        request: ChatStreamRequest | ChatResumeRequest,
    ) -> AsyncGenerator[ServerSentEvent, None]:
        title_task: asyncio.Task[str | None] | None = None
        run_id = uuid4().hex
        kb_ids = tuple(str(kid) for kid in request.kb_ids)
        if isinstance(request, ChatResumeRequest):
            graph_input = Command(resume={request.interrupt_id: request.decision.model_dump()})
        else:
            graph_input = {
                "messages": [HumanMessage(
                    content=request.message, additional_kwargs={"turn_started_at": time.time()},
                )],
                "run_context": {"agent_id": request.agent_id, "kb_ids": list(kb_ids), "models": request.models},
            }
            if thread.title_source == "default":
                title_task = asyncio.create_task(
                    self._auto_rename_thread(thread.user_id, thread.id, request.message, request.models.get("title"))
                )

        events = translate_graph_stream(
            graph=graph,
            graph_input=graph_input,
            config={"configurable": {"thread_id": str(thread.id)}},
            context=AgentRuntimeContext(
                user_id=thread.user_id,
                agent_id=request.agent_id,
                kb_ids=kb_ids,
                models=request.models,
            ),
            run_id=run_id,
            thread_id=thread.id,
            agent_id=request.agent_id,
        )
        if title_task is None:
            async with aclosing(events):
                async for event in events:
                    yield event
            return

        outgoing: asyncio.Queue[ServerSentEvent | None] = asyncio.Queue(maxsize=8)
        started = asyncio.Event()

        async def publish_title() -> None:
            title = await title_task
            await started.wait()
            if title:
                await outgoing.put(make_sse("thread_title", {
                    "run_id": run_id, "thread_id": str(thread.id), "title": title,
                }))

        title_publisher = asyncio.create_task(publish_title())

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
            await asyncio.gather(title_task, title_publisher, graph_publisher, return_exceptions=True)
