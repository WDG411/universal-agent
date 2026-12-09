# 对话应用服务负责命令校验、执行权、首轮标题、额度消耗记录、403 耗尽标记、执行记录与回复后合规事件推送。LangGraph 对象与 SSE 编码分别位于引擎和 HTTP 层。

import asyncio
from collections.abc import AsyncGenerator
from contextlib import aclosing, asynccontextmanager
from contextvars import ContextVar
import time
from typing import Any
from uuid import UUID, uuid4

from anyio import move_on_after

from app.common.knowledge import KnowledgeLookup, ScopedEmbeddingsLookup
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.llm.registry import ModelNotFoundError, ModelRegistry
from app.infra.llm.roles import list_model_role_options
from app.infra.model_quota import (
    estimate_text_tokens,
    is_free_tier_exhausted_error,
    mark_model_quota_exhausted,
    record_model_quota_usage,
)
from app.infra.system_settings import get_system_prompt_overrides
from app.modules.conversations.models import ChatThread
from app.modules.conversations.service import ChatThreadService
from app.modules.models.service import get_user_catalog

from .concurrency import RunGate, RunLease, RunLeaseLostError
from .engine.execution import RunExecution
from .engine.state import AgentRuntimeContext
from .events import RunEvent
from .exceptions import (
    InterruptMismatchError,
    NoPendingInterruptError,
    ThreadBusyError,
    ThreadInterruptedError,
)
from .repository import RunAttemptRepository, RunAttemptStatus
from .schemas import ChatResumeRequest, ChatStreamRequest
from .thread_events import ThreadEventBus

logger = get_logger(__name__)
_CURRENT_LEASE: ContextVar[RunLease | None] = ContextVar("chat_run_lease", default=None)
_CHECKPOINT_LOCK_WAIT_SECONDS = 30.0
_CHECKPOINT_LOCK_POLL_SECONDS = 0.25


class ChatService:
    """校验执行请求，持有会话执行权，并流式发布对话事件。"""

    def __init__(
        self,
        thread_service: ChatThreadService,
        execution: RunExecution,
        gate: RunGate,
        knowledge_lookup: KnowledgeLookup | None = None,
        attempts: RunAttemptRepository | None = None,
        scoped_embeddings_lookup: ScopedEmbeddingsLookup | None = None,
        thread_events: ThreadEventBus | None = None,
    ) -> None:
        self.thread_service = thread_service
        self.execution = execution
        self.gate = gate
        self.knowledge_lookup = knowledge_lookup
        self.attempts = attempts
        self.scoped_embeddings_lookup = scoped_embeddings_lookup
        self.thread_events = thread_events

    @asynccontextmanager
    async def _acquire_checkpoint_write_lock(self, thread_id: UUID) -> AsyncGenerator[None, None]:
        """后台合规审核回写检查点前短暂争抢会话锁，避免与用户发起的新一轮执行并发写检查点。"""
        deadline = time.monotonic() + _CHECKPOINT_LOCK_WAIT_SECONDS
        while True:
            try:
                async with self.gate.reserve(thread_id):
                    yield
                    return
            except ThreadBusyError:
                if time.monotonic() >= deadline:
                    logger.warning("后台合规回写等待会话锁超时，放弃本次回写", thread_id=str(thread_id))
                    raise
                await asyncio.sleep(_CHECKPOINT_LOCK_POLL_SECONDS)

    async def _validate_model_selections(self, user_id: int, request: ChatStreamRequest, catalog: ModelRegistry) -> None:
        if not request.models:
            return
        options = {item.role: item.models for item in list_model_role_options(catalog)}
        for role, model in request.models.items():
            if model not in options[role]:
                raise ApplicationError(
                    f"模型 {model!r} 不适用于职责 {role}", code="INVALID_ROLE_MODEL", status_code=422,
                )
        embedding = request.models.get("embedding")
        if embedding and request.kb_ids and self.scoped_embeddings_lookup is not None:
            scoped_models = await self.scoped_embeddings_lookup(user_id, request.kb_ids)
            if any(model_name != embedding for model_name in scoped_models):
                raise ConflictError(
                    "所选向量模型与挂载知识库的索引不兼容", code="EMBEDDING_INDEX_CONFLICT",
                )

    @staticmethod
    def _validate_resume_reply_model(
        request: ChatResumeRequest,
        response_branch: str | None,
        catalog: ModelRegistry,
    ) -> None:
        """HITL 恢复前校验原轮次实际使用的回复模型是否仍可用，不可用时保留原中断卡片。"""
        reply_role = response_branch if response_branch in ("chitchat", "normal") else "normal"
        available = catalog.list_models()
        defaults = request.default_models or {}
        try:
            selected = request.models.get(reply_role) or defaults.get(reply_role) or catalog.resolve_role(reply_role)
        except ModelNotFoundError:
            selected = None
        if selected not in available:
            raise ApplicationError(
                "原轮次使用的回复模型已停用或不可用，请在模型控制台恢复后再提交",
                code="MODEL_ROLE_UNAVAILABLE",
                status_code=409,
            )

    @asynccontextmanager
    async def prepare_run(
        self, user_id: int, request: ChatStreamRequest | ChatResumeRequest,
    ) -> AsyncGenerator[tuple[RunExecution, ChatThread, ChatStreamRequest | ChatResumeRequest], None]:
        """在开流前校验状态，由请求生命周期持有会话执行权并传播租约状态。"""
        thread = await self.thread_service.require_owned(user_id, request.thread_id)
        execution = self.execution
        async with self.gate.reserve(thread.id) as lease:
            lease_token = _CURRENT_LEASE.set(lease)
            try:
                checkpoint = await execution.checkpoint(thread.id)
                pending = checkpoint.pending_interrupt
                if isinstance(request, ChatResumeRequest):
                    if pending is None:
                        raise NoPendingInterruptError()
                    if pending.interrupt_id != request.interrupt_id:
                        raise InterruptMismatchError()
                    request._run_context = checkpoint.original_context
                    catalog = await get_user_catalog(user_id)
                    self._validate_resume_reply_model(request, checkpoint.response_branch, catalog)
                elif pending is not None:
                    raise ThreadInterruptedError()
                else:
                    catalog = await get_user_catalog(user_id)
                    await self._validate_model_selections(user_id, request, catalog)
                    available = catalog.list_models()
                    for role in ("router", "chitchat", "normal", "reviewer"):
                        try:
                            selected = request.models.get(role) or catalog.resolve_role(role)
                        except ModelNotFoundError:
                            selected = None
                        if selected not in available:
                            raise ApplicationError("请在模型控制台设置对话默认模型", code="MODEL_ROLE_UNAVAILABLE", status_code=422)

                lease.ensure_valid()
                await self.thread_service.touch_thread(thread)
                yield execution, thread, request
            finally:
                _CURRENT_LEASE.reset(lease_token)

    async def stream_run(
        self,
        execution: RunExecution,
        thread: ChatThread,
        request: ChatStreamRequest | ChatResumeRequest,
        *,
        lease: RunLease | None = None,
    ) -> AsyncGenerator[RunEvent, None]:
        run_id = uuid4()
        status: RunAttemptStatus = "cancelled"
        recorded = False
        active_lease = lease if lease is not None else _CURRENT_LEASE.get()
        input_text = request.message if isinstance(request, ChatStreamRequest) else ""
        output_parts: list[str] = []
        active_role = "router"
        try:
            if active_lease is not None:
                active_lease.ensure_valid()
            if self.attempts is not None:
                await self.attempts.start(
                    run_id,
                    thread.id,
                    graph_version=execution.graph_version,
                    operation="resume" if isinstance(request, ChatResumeRequest) else "start",
                )
            async with aclosing(self._stream_events(run_id.hex, execution, thread, request, active_lease)) as events:
                async for event in events:
                    if active_lease is not None and not active_lease.is_valid:
                        raise RunLeaseLostError(active_lease.reason or "会话执行锁已失效")
                    if event.event == "node_start":
                        node_name = str(event.data.get("node") or "")
                        if node_name.startswith("route"):
                            active_role = "router"
                        elif node_name.startswith("chitchat"):
                            active_role = "chitchat"
                        elif node_name.startswith("normal"):
                            active_role = "normal"
                        elif node_name.startswith("voice"):
                            active_role = "normal" if request.kb_ids else "chitchat"
                    elif event.event == "token":
                        chunk_text = event.data.get("content") or ""
                        reasoning_text = event.data.get("reasoning") or ""
                        if isinstance(chunk_text, str) and chunk_text:
                            output_parts.append(chunk_text)
                        if isinstance(reasoning_text, str) and reasoning_text:
                            output_parts.append(reasoning_text)
                    elif event.event == "error":
                        err_msg = str(event.data.get("message") or "")
                        if is_free_tier_exhausted_error(err_msg):
                            await self._mark_role_exhausted(thread.user_id, request, active_role)
                    if event.event == "done":
                        status = event.data["status"]
                        recorded = await self._finish_attempt(run_id, status)
                    yield event
        except RunLeaseLostError as exc:
            status = "error"
            recorded = await self._finish_attempt(run_id, status)
            logger.warning("会话执行锁失效，中止旧流写入", thread_id=str(thread.id), run_id=str(run_id), reason=exc.message)
            yield RunEvent("error", {"run_id": run_id.hex, "code": exc.code, "message": exc.message})
            yield RunEvent("done", {"run_id": run_id.hex, "status": "error"})
        except Exception as exc:
            status = "error"
            if is_free_tier_exhausted_error(exc):
                await self._mark_role_exhausted(thread.user_id, request, active_role)
            raise
        finally:
            if not recorded:
                await self._finish_attempt(run_id, status)
            if output_parts:
                await self._record_chat_quota(thread.user_id, request, active_role, input_text, "".join(output_parts))

    @staticmethod
    async def _resolve_role_model_ref(
        user_id: int,
        request: ChatStreamRequest | ChatResumeRequest,
        role: str,
    ) -> str | None:
        model_ref = request.models.get(role) if isinstance(request.models, dict) else None
        if not model_ref and isinstance(request, ChatResumeRequest) and isinstance(request.default_models, dict):
            model_ref = request.default_models.get(role)
        if not model_ref:
            try:
                catalog = await get_user_catalog(user_id)
                model_ref = catalog.resolve_role(role)
            except Exception:
                model_ref = None
        return model_ref

    @classmethod
    async def _mark_role_exhausted(
        cls,
        user_id: int,
        request: ChatStreamRequest | ChatResumeRequest,
        role: str,
    ) -> None:
        model_ref = await cls._resolve_role_model_ref(user_id, request, role)
        if model_ref:
            await mark_model_quota_exhausted(user_id=user_id, model_ref=model_ref)

    @classmethod
    async def _record_chat_quota(
        cls,
        user_id: int,
        request: ChatStreamRequest | ChatResumeRequest,
        branch: str,
        input_text: str,
        output_text: str,
    ) -> None:
        estimated = estimate_text_tokens(input_text) + estimate_text_tokens(output_text)
        if estimated <= 0:
            return
        role = "chitchat" if branch == "chitchat" else "normal"
        model_ref = await cls._resolve_role_model_ref(user_id, request, role)
        if model_ref:
            await record_model_quota_usage(user_id=user_id, model_ref=model_ref, amount=estimated)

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

    async def _publish_compliance_violation(
        self,
        user_id: int,
        thread_id: UUID,
        run_id: str,
        payload: dict[str, Any],
    ) -> None:
        if self.thread_events is None:
            return
        await self.thread_events.publish(
            user_id,
            "compliance_violation",
            {
                "thread_id": str(thread_id),
                "run_id": run_id,
                **payload,
            },
        )

    async def _stream_events(
        self,
        run_id: str,
        execution: RunExecution,
        thread: ChatThread,
        request: ChatStreamRequest | ChatResumeRequest,
        lease: RunLease | None = None,
    ) -> AsyncGenerator[RunEvent, None]:
        is_new_message = isinstance(request, ChatStreamRequest)
        try:
            system_prompts = await get_system_prompt_overrides()
        except Exception:
            logger.warning("读取系统提示词覆盖失败，回落内置默认提示词", exc_info=True)
            system_prompts = {}

        async def _on_violation(tid: UUID, rid: str, payload: dict[str, Any]) -> None:
            await self._publish_compliance_violation(thread.user_id, tid, rid, payload)

        events = execution.events(
            message=request.message if is_new_message else None,
            resume=None if is_new_message else (request.interrupt_id, request.decision),
            context=AgentRuntimeContext(
                user_id=thread.user_id,
                kb_ids=tuple(str(kid) for kid in request.kb_ids),
                models=request.models,
                default_models=None if is_new_message else request.default_models,
                knowledge_lookup=self.knowledge_lookup,
                needs_title=is_new_message and thread.title_source == "default",
                system_prompts=system_prompts,
            ),
            run_id=run_id,
            thread_id=thread.id,
            voice_mode=bool(is_new_message and request.voice_mode),
            on_compliance_violation=_on_violation if self.thread_events is not None else None,
            checkpoint_write_lock=self._acquire_checkpoint_write_lock,
        )
        async with aclosing(events):
            async for event in events:
                if lease is not None:
                    lease.ensure_valid()
                if event.event == "thread_title":
                    try:
                        applied = await self.thread_service.apply_auto_title(
                            thread.user_id, thread.id, event.data["title"],
                        )
                    except Exception:
                        logger.warning("会话自动命名写入失败", thread_id=str(thread.id), exc_info=True)
                        continue
                    if not applied:
                        continue
                yield event
