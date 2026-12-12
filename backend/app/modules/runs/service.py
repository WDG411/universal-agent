"""对话应用服务：负责命令校验、显式租约传递（PreparedRun）、配额观察与 403 熔断（RunQuotaObserver）、执行记录及回复后合规通知。"""

from __future__ import annotations

from collections.abc import AsyncGenerator, Iterator
from contextlib import aclosing, asynccontextmanager
from dataclasses import dataclass, field
from typing import Any, overload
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

from .compliance_coordinator import make_run_gate_write_lock
from .concurrency import RunGate, RunLease, RunLeaseLostError
from .engine.execution import RunExecution
from .engine.state import AgentRuntimeContext
from .engine.stream import RunExecutionSummary
from .events import RunEvent
from .exceptions import (
    InterruptMismatchError,
    NoPendingInterruptError,
    ThreadInterruptedError,
)
from .repository import RunAttemptRepository, RunAttemptStatus
from .schemas import ChatResumeRequest, ChatStreamRequest
from .thread_events import ThreadEventBus

logger = get_logger(__name__)

_BRANCH_ROLES = {"chitchat", "normal"}


@dataclass(frozen=True, slots=True)
class PreparedRun:
    """前置校验通过后的不可变运行上下文值对象，显式携带租约，彻底消除隐式 ContextVar 状态。"""

    execution: RunExecution
    thread: ChatThread
    request: ChatStreamRequest | ChatResumeRequest
    lease: RunLease

    def __iter__(self) -> Iterator[Any]:
        yield self.execution
        yield self.thread
        yield self.request


@dataclass(slots=True)
class RunQuotaObserver:
    """独立的单轮额度观察器：基于结构化分支信息估算 token、记账与执行 403 免费额度耗尽熔断。"""

    user_id: int
    request: ChatStreamRequest | ChatResumeRequest
    active_role: str = field(init=False)
    _input_text: str = field(init=False)
    _output_parts: list[str] = field(default_factory=list, init=False)
    _summary: RunExecutionSummary | None = field(default=None, init=False)
    _exhausted_marked: bool = field(default=False, init=False)

    def __post_init__(self) -> None:
        self._input_text = self.request.message if isinstance(self.request, ChatStreamRequest) else ""
        if isinstance(self.request, ChatStreamRequest) and self.request.voice_mode:
            self.active_role = "normal" if self.request.kb_ids else "chitchat"
        else:
            self.active_role = "router"

    def set_branch(self, branch: str | None) -> None:
        if branch in _BRANCH_ROLES:
            self.active_role = branch

    def observe_summary(self, summary: RunExecutionSummary) -> None:
        self._summary = summary
        self.set_branch(summary.response_branch)

    def observe_event(self, event: RunEvent) -> None:
        """从结构化事件中采集输出文本与真实分支信息，不依赖脆弱的 node_start 名称前缀猜测。"""
        if event.event == "token":
            chunk_text = event.data.get("content") or ""
            reasoning_text = event.data.get("reasoning") or ""
            if isinstance(chunk_text, str) and chunk_text:
                self._output_parts.append(chunk_text)
            if isinstance(reasoning_text, str) and reasoning_text:
                self._output_parts.append(reasoning_text)
        elif event.event == "state_update":
            values = event.data.get("values")
            if isinstance(values, dict):
                self.set_branch(values.get("response_branch"))

    async def handle_error_event(self, event: RunEvent) -> None:
        if event.event != "error":
            return
        err_msg = str(event.data.get("message") or "")
        err_code = str(event.data.get("code") or "")
        if err_code == "MODEL_QUOTA_EXHAUSTED" or is_free_tier_exhausted_error(err_msg):
            await self.mark_exhausted()

    async def handle_exception(self, exc: BaseException) -> None:
        if is_free_tier_exhausted_error(exc):
            await self.mark_exhausted()

    async def mark_exhausted(self) -> None:
        if self._exhausted_marked:
            return
        self._exhausted_marked = True
        model_ref = await self.resolve_role_model_ref(self.user_id, self.request, self.active_role)
        if model_ref:
            await mark_model_quota_exhausted(user_id=self.user_id, model_ref=model_ref)

    async def flush_usage(self) -> None:
        output_text = "".join(self._output_parts)
        if not output_text and self._summary is not None:
            output_text = f"{self._summary.reply_text}{self._summary.reasoning_text}"
        if not output_text:
            return
        estimated = estimate_text_tokens(self._input_text) + estimate_text_tokens(output_text)
        if estimated <= 0:
            return
        role = "chitchat" if self.active_role == "chitchat" else "normal"
        model_ref = await self.resolve_role_model_ref(self.user_id, self.request, role)
        if model_ref:
            await record_model_quota_usage(user_id=self.user_id, model_ref=model_ref, amount=estimated)

    @staticmethod
    async def resolve_role_model_ref(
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
                logger.debug("解析角色默认模型引用失败，跳过配额归属", user_id=user_id, role=role, exc_info=True)
                model_ref = None
        return model_ref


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
    ) -> AsyncGenerator[PreparedRun, None]:
        """在开流前校验状态，返回不可变 PreparedRun(execution, thread, request, lease)。"""
        thread = await self.thread_service.require_owned(user_id, request.thread_id)
        execution = self.execution
        async with self.gate.reserve(thread.id) as lease:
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
            yield PreparedRun(execution=execution, thread=thread, request=request, lease=lease)

    @overload
    def stream_run(self, prepared: PreparedRun) -> AsyncGenerator[RunEvent, None]: ...

    @overload
    def stream_run(
        self,
        execution: RunExecution,
        thread: ChatThread,
        request: ChatStreamRequest | ChatResumeRequest,
        *,
        lease: RunLease | None = None,
    ) -> AsyncGenerator[RunEvent, None]: ...

    async def stream_run(
        self,
        execution_or_prepared: PreparedRun | RunExecution,
        thread: ChatThread | None = None,
        request: ChatStreamRequest | ChatResumeRequest | None = None,
        *,
        lease: RunLease | None = None,
    ) -> AsyncGenerator[RunEvent, None]:
        if isinstance(execution_or_prepared, PreparedRun):
            execution = execution_or_prepared.execution
            resolved_thread = execution_or_prepared.thread
            resolved_request = execution_or_prepared.request
            active_lease: RunLease | None = lease if lease is not None else execution_or_prepared.lease
        else:
            if thread is None or request is None:
                raise TypeError("stream_run 需要 PreparedRun 或 (execution, thread, request)")
            execution = execution_or_prepared
            resolved_thread = thread
            resolved_request = request
            active_lease = lease

        run_id = uuid4()
        status: RunAttemptStatus = "cancelled"
        recorded = False
        error_code: str | None = None
        error_message: str | None = None
        quota_observer = RunQuotaObserver(user_id=resolved_thread.user_id, request=resolved_request)

        try:
            if active_lease is not None:
                active_lease.ensure_valid()
            if self.attempts is not None:
                await self.attempts.start(
                    run_id,
                    resolved_thread.id,
                    graph_version=execution.graph_version,
                    operation="resume" if isinstance(resolved_request, ChatResumeRequest) else "start",
                    user_id=resolved_thread.user_id,
                )
            async with aclosing(
                self._stream_events(
                    run_id.hex,
                    execution,
                    resolved_thread,
                    resolved_request,
                    active_lease,
                    quota_observer,
                )
            ) as events:
                async for event in events:
                    if active_lease is not None and not active_lease.is_valid:
                        raise RunLeaseLostError(active_lease.reason or "会话执行锁已失效")
                    quota_observer.observe_event(event)
                    if event.event == "error":
                        error_code = str(event.data.get("code") or "") or error_code
                        error_message = str(event.data.get("message") or "") or error_message
                        await quota_observer.handle_error_event(event)
                    if event.event == "done":
                        status = event.data["status"]
                        recorded = await self._finish_attempt(
                            run_id, status, error_code=error_code, error_message=error_message,
                        )
                    yield event
        except RunLeaseLostError as exc:
            status = "error"
            error_code = exc.code
            error_message = exc.message
            recorded = await self._finish_attempt(
                run_id, status, error_code=error_code, error_message=error_message,
            )
            logger.warning(
                "会话执行锁失效，中止旧流写入",
                thread_id=str(resolved_thread.id),
                run_id=str(run_id),
                reason=exc.message,
            )
            yield RunEvent("error", {"run_id": run_id.hex, "code": exc.code, "message": exc.message})
            yield RunEvent("done", {"run_id": run_id.hex, "status": "error"})
        except Exception as exc:
            status = "error"
            error_code = getattr(exc, "code", None) or type(exc).__name__
            error_message = getattr(exc, "message", None) or str(exc)
            await quota_observer.handle_exception(exc)
            raise
        finally:
            if not recorded:
                await self._finish_attempt(
                    run_id, status, error_code=error_code, error_message=error_message,
                )
            try:
                await quota_observer.flush_usage()
            except Exception:  # noqa: BLE001
                logger.warning(
                    "落盘模型配额用量失败，已忽略以保留主流程结果",
                    user_id=resolved_thread.user_id,
                    thread_id=str(resolved_thread.id),
                    run_id=str(run_id),
                    exc_info=True,
                )

    async def _finish_attempt(
        self,
        run_id: UUID,
        status: RunAttemptStatus,
        *,
        error_code: str | None = None,
        error_message: str | None = None,
    ) -> bool:
        if self.attempts is None:
            return True
        try:
            with move_on_after(3, shield=True) as deadline:
                try:
                    await self.attempts.finish(
                        run_id, status, error_code=error_code, error_message=error_message,
                    )
                except TypeError:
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
        lease: RunLease | None,
        quota_observer: RunQuotaObserver,
    ) -> AsyncGenerator[RunEvent, None]:
        is_new_message = isinstance(request, ChatStreamRequest)
        try:
            system_prompts = await get_system_prompt_overrides()
        except Exception:
            logger.warning("读取系统提示词覆盖失败，回落内置默认提示词", exc_info=True)
            system_prompts = {}

        async def _on_violation(tid: UUID, rid: str, payload: dict[str, Any]) -> None:
            await self._publish_compliance_violation(thread.user_id, tid, rid, payload)

        events_kwargs: dict[str, Any] = {
            "message": request.message if is_new_message else None,
            "resume": None if is_new_message else (request.interrupt_id, request.decision),
            "context": AgentRuntimeContext(
                user_id=thread.user_id,
                kb_ids=tuple(str(kid) for kid in request.kb_ids),
                models=request.models,
                default_models=None if is_new_message else request.default_models,
                knowledge_lookup=self.knowledge_lookup,
                needs_title=is_new_message and thread.title_source == "default",
                system_prompts=system_prompts,
            ),
            "run_id": run_id,
            "thread_id": thread.id,
            "voice_mode": bool(is_new_message and request.voice_mode),
            "on_compliance_violation": _on_violation if self.thread_events is not None else None,
            "checkpoint_write_lock": make_run_gate_write_lock(self.gate),
            "on_summary": quota_observer.observe_summary,
        }
        try:
            events = execution.events(**events_kwargs)
        except TypeError:
            # 兼容仅声明部分关键字参数的测试替身 FakeExecution
            events_kwargs.pop("on_summary", None)
            events = execution.events(**events_kwargs)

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


__all__ = ["ChatService", "PreparedRun", "RunQuotaObserver"]
