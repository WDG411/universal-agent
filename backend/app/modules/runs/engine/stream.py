# 将 LangGraph 的任务、增量消息和状态更新映射为公开事件。回复正文实时直出并在输出完毕后立刻结束对话，合规审核在回复完成后于后台异步执行，命中违规再回写检查点并通知前端替换为违规卡片。

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, Awaitable, Callable, Iterator
from contextlib import AbstractAsyncContextManager, aclosing, nullcontext
from dataclasses import dataclass, field
from functools import singledispatchmethod
import re
import time
from typing import Any
from uuid import UUID

from langchain_core.messages import AIMessage, AIMessageChunk, HumanMessage, RemoveMessage, ToolMessage
from langgraph.graph.state import CompiledStateGraph

from app.core.logging import get_logger
from app.infra.llm.registry import ModelNotFoundError
from app.infra.model_quota import is_free_tier_exhausted_error

from ..events import DoneFields, RunEvent, RunEventName
from .checkpoint_writer import persist_compliance_violation, persist_turn_approved, persist_turn_completed
from .compliance_monitor import StreamingComplianceMonitor, extract_recent_conversation_history
from .router import find_latest_user_query
from .serialization import (
    extract_message_reasoning,
    extract_message_text,
    extract_pending_interrupt,
    extract_progress_text,
    is_internal_message,
    knowledge_sources,
    serialize_state_values,
)
from .state import AgentRuntimeContext
from .strategies import ReviewStrategy
from .turn_timing import latest_assistant_reply, latest_user_message, turn_duration_ms

logger = get_logger(__name__)
_INTERNAL_MODEL_NODES = {"route_node", "review_node"}
_SECRET_TOKEN_RE = re.compile(r"\b(?:sk|Bearer)\s*[-_:]?\s*[A-Za-z0-9._-]{8,}", re.IGNORECASE)

ComplianceViolationCallback = Callable[[UUID, str, dict[str, Any]], Awaitable[None]]
CheckpointWriteLockFactory = Callable[[UUID], AbstractAsyncContextManager[Any]]
BackgroundTaskSpawner = Callable[[Awaitable[None]], asyncio.Task[None]]


def _sanitize_error_detail(exc: BaseException, limit: int = 180) -> str:
    raw = " ".join(str(exc).split())
    if not raw:
        return type(exc).__name__
    cleaned = _SECRET_TOKEN_RE.sub("[REDACTED]", raw)
    return cleaned[:limit] + ("..." if len(cleaned) > limit else "")


def classify_execution_error(exc: BaseException) -> tuple[str, str]:
    """将上游模型/运行异常映射为稳定错误码与对用户可读的恢复提示（附脱敏异常摘要便于排障）。"""
    detail = _sanitize_error_detail(exc)
    if is_free_tier_exhausted_error(exc):
        return (
            "MODEL_QUOTA_EXHAUSTED",
            "当前模型免费额度已用尽，请在模型控制台切换其他可用模型后重试（AllocationQuota.FreeTierOnly）。",
        )

    status_code = getattr(exc, "status_code", None)
    details = f"{exc} {getattr(exc, 'body', '') or ''}".lower()

    if status_code == 401 or "invalid_api_key" in details or "unauthorized" in details or "authentication" in details:
        return ("MODEL_AUTH_ERROR", f"模型平台鉴权失败，请检查平台 API Key 是否有效（{detail}）")
    if (
        isinstance(exc, ModelNotFoundError)
        or "model_not_found" in details
        or ("model" in details and ("does not exist" in details or "not found" in details))
    ):
        return ("MODEL_NOT_FOUND", f"当前所选模型不存在或已下线，请在模型控制台切换可用模型（{detail}）")
    if status_code == 400 or any(
        token in details for token in ("invalid_parameter", "tool_choice", "tools is not supported", "not support")
    ):
        return ("MODEL_UNSUPPORTED_REQUEST", f"当前所选模型不支持本轮对话或工具调用，请切换通用对话模型（{detail}）")
    if status_code == 429 or isinstance(exc, TimeoutError) or any(
        token in details for token in ("timeout", "timed out", "rate limit", "too many requests", "connect")
    ):
        return ("MODEL_UPSTREAM_UNAVAILABLE", f"模型服务暂时繁忙或连接超时，请稍后重试（{detail}）")
    return ("AGENT_EXECUTION_ERROR", f"本次回复未能完成（{detail}）")


def _subgraph_root(namespace: tuple[Any, ...]) -> str | None:
    """提取子图顶层节点名（例如 ('normal:3a8d...',) -> 'normal'）"""
    if not namespace:
        return None
    return str(namespace[0]).split(":", 1)[0]


def _format_node_label(namespace: tuple[Any, ...], node_name: str | None) -> str | None:
    """将子图命名空间与叶子节点拼为可读阶段名（如 normal.model / route_node）"""
    if not node_name:
        return None
    parent = _subgraph_root(namespace)
    if parent and node_name != parent:
        return f"{parent}.{node_name}"
    return str(node_name)


def _has_nostream_tag(metadata: Any) -> bool:
    """判断当前模型分片是否携带内部静默标签 nostream"""
    if not isinstance(metadata, dict):
        return False
    tags = metadata.get("tags")
    return isinstance(tags, (list, tuple, set)) and "nostream" in tags


def _extract_incoming_user_message(graph_input: Any) -> HumanMessage | None:
    if isinstance(graph_input, dict):
        return latest_user_message(graph_input.get("messages") or [])
    return None


@dataclass(slots=True)
class GraphStreamTranslator:
    """有状态流式事件适配器（Adapter + Single-Dispatch）：

    负责将单轮 LangGraph 多模式子图流（tasks、messages、updates）实时翻译为前端协议约定的公开事件序列；
    回复输出完毕后立刻结束本轮对话，并在后台对完整回复与多轮上下文异步执行合规审核，判定违规后回写检查点并推送前端替换卡片。
    """

    run_id: str
    thread_id: UUID
    review_strategy: ReviewStrategy | None = None
    on_compliance_violation: ComplianceViolationCallback | None = None
    checkpoint_write_lock: CheckpointWriteLockFactory | None = None
    spawn_background_task: BackgroundTaskSpawner | None = None
    _started_at: float = field(default_factory=time.perf_counter, init=False)
    _interrupted: bool = field(default=False, init=False)
    _seen_tool_calls: set[str] = field(default_factory=set, init=False)
    _seen_tool_results: set[str] = field(default_factory=set, init=False)
    _seen_subgraphs: set[str] = field(default_factory=set, init=False)
    _published_answers: set[str] = field(default_factory=set, init=False)
    _last_streamed_message_id: str | None = field(default=None, init=False)
    _last_snapshot: Any = field(default=None, init=False)
    _monitor: StreamingComplianceMonitor | None = field(default=None, init=False)

    def _event(self, event: RunEventName, **fields: Any) -> RunEvent:
        """为公开事件附加执行标识"""
        return RunEvent(event, {"run_id": self.run_id, **fields})

    def _elapsed_ms(self) -> float:
        return round((time.perf_counter() - self._started_at) * 1000, 1)

    def _on_task(self, namespace: tuple[Any, ...], chunk: dict[str, Any]) -> Iterator[RunEvent]:
        """只发布节点名与任务 ID，避免透传 LangGraph 的内部输入和结果。"""
        name = chunk.get("name")
        task_id = chunk.get("id")
        if not name or not task_id or str(name).startswith("__"):
            return
        node = _format_node_label(namespace, name)
        event = "node_end" if "result" in chunk else "node_start"
        yield self._event(event, node=node, task_id=str(task_id))

    def handle_chunk(
        self,
        namespace: tuple[Any, ...],
        mode: str,
        chunk: Any,
    ) -> Iterator[RunEvent]:
        """按流模式路由单帧事件"""
        subgraph_name = _subgraph_root(namespace)
        if subgraph_name:
            self._seen_subgraphs.add(subgraph_name)

        if mode == "tasks" and isinstance(chunk, dict):
            yield from self._on_task(namespace, chunk)
        elif mode == "messages":
            yield from self._on_messages_chunk(namespace, chunk)
        elif mode == "updates" and isinstance(chunk, dict):
            yield from self._on_updates_chunk(namespace, chunk)

    def _on_messages_chunk(
        self,
        namespace: tuple[Any, ...],
        chunk: tuple[Any, Any],
    ) -> Iterator[RunEvent]:
        """处理逐 Token 增量分片（messages 模式）"""
        message_chunk, metadata = chunk
        node = metadata.get("langgraph_node") if isinstance(metadata, dict) else None
        if (
            _has_nostream_tag(metadata)
            or node in _INTERNAL_MODEL_NODES
            or _subgraph_root(namespace) in _INTERNAL_MODEL_NODES
            or is_internal_message(message_chunk)
        ):
            return

        if not isinstance(message_chunk, AIMessageChunk) or getattr(message_chunk, "tool_call_chunks", None):
            return

        text = extract_message_text(message_chunk.content)
        reasoning = extract_message_reasoning(message_chunk)
        if not text and not reasoning:
            return

        msg_id = str(message_chunk.id or f"msg_{self.run_id}")
        self._last_streamed_message_id = msg_id
        if self._monitor is not None and text:
            self._monitor.feed_token(msg_id, text)
        extra = {"reasoning": reasoning} if reasoning else {}
        yield self._event("token", message_id=msg_id, content=text, provisional=False, **extra)

    def _on_updates_chunk(
        self,
        namespace: tuple[Any, ...],
        chunk: dict[str, Any],
    ) -> Iterator[RunEvent]:
        """处理节点完成增量与中断信号（updates 模式）"""
        for node_name, update in chunk.items():
            if node_name == "__interrupt__":
                self._interrupted = True
                continue
            if not namespace and node_name in self._seen_subgraphs:
                continue
            if not isinstance(update, dict):
                continue
            if not namespace and node_name == "route_node":
                if self._monitor is not None and (branch := update.get("response_branch")) in ("chitchat", "normal"):
                    self._monitor.set_branch(branch)
                if title := update.get("suggested_title"):
                    yield self._event("thread_title", thread_id=str(self.thread_id), title=title)
                continue
            for message in update.get("messages") or []:
                if node_name == "review_node" and not isinstance(message, (RemoveMessage, AIMessage)):
                    continue
                if is_internal_message(message):
                    continue
                yield from self._translate_message(message)

    @singledispatchmethod
    def _translate_message(self, _message: Any) -> Iterator[RunEvent]:
        """默认忽略无需推送给前端的消息类型（如 HumanMessage / SystemMessage）"""
        return
        yield  # pragma: no cover

    @_translate_message.register
    def _(self, message: RemoveMessage) -> Iterator[RunEvent]:
        """撤回草稿时通知前端同步移除已流式渲染的草稿气泡"""
        target_id = str(message.id or "")
        if target_id and target_id in self._published_answers:
            self._published_answers.discard(target_id)
            yield self._event("message_remove", message_id=target_id)

    @_translate_message.register
    def _(self, message: AIMessage) -> Iterator[RunEvent]:
        """提取并去重推送模型发起的工具调用与完整正文事件"""
        msg_id = str(message.id or f"msg_{self.run_id}")
        content = extract_message_text(message.content)
        if content.strip() and not message.tool_calls and msg_id not in self._published_answers:
            self._published_answers.add(msg_id)
            self._last_streamed_message_id = msg_id
            if self._monitor is not None:
                self._monitor.feed_answer(msg_id, content)
            yield self._event("answer", message_id=msg_id, content=content)

        for tool_call in message.tool_calls or []:
            tc_id = str(tool_call.get("id") or "")
            if not tc_id or tc_id in self._seen_tool_calls:
                continue
            self._seen_tool_calls.add(tc_id)
            tc_name = str(tool_call.get("name") or "")
            raw_args = tool_call.get("args")
            if tc_name == "report_progress":
                if text := extract_progress_text(raw_args):
                    yield self._event("progress", message_id=msg_id, progress_id=tc_id, text=text)
                continue
            logger.info("Agent 发起工具调用", run_id=self.run_id, tool_name=tc_name, tool_call_id=tc_id)
            yield self._event(
                "tool_call",
                message_id=msg_id,
                tool_call_id=tc_id,
                name=tc_name,
                args=raw_args if isinstance(raw_args, dict) else {},
            )

    @_translate_message.register
    def _(self, message: ToolMessage) -> Iterator[RunEvent]:
        """提取并去重推送工具执行结果事件"""
        if message.name == "report_progress":
            return
        tc_id = str(message.tool_call_id or "")
        dedup_key = str(message.id or tc_id)
        if not dedup_key or dedup_key in self._seen_tool_results:
            return

        self._seen_tool_results.add(dedup_key)
        output_text = extract_message_text(message.content)
        if self._monitor is not None:
            self._monitor.add_tool_context(str(message.name or ""), output_text)
        yield self._event(
            "tool_result",
            tool_call_id=tc_id,
            name=str(message.name or ""),
            output=output_text,
            sources=[source.model_dump() for source in knowledge_sources(message)],
            is_error=message.status == "error",
        )

    async def _run_background_compliance_review(
        self,
        *,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        monitor: StreamingComplianceMonitor,
        target_message_id: str,
        incoming_user_message: HumanMessage | None,
    ) -> None:
        """在回复完成后于后台执行合规审核；若违规，原地替换检查点并推送前端替换卡片。"""
        try:
            verdict = await monitor.review_completed_turn()
            if verdict is None:
                return
            lock_cm = (
                self.checkpoint_write_lock(self.thread_id)
                if self.checkpoint_write_lock is not None
                else nullcontext()
            )
            async with lock_cm:
                if not verdict.passed:
                    payload = await persist_compliance_violation(
                        graph,
                        config,
                        verdict=verdict,
                        target_message_id=target_message_id,
                        incoming_user_message=incoming_user_message,
                    )
                else:
                    await persist_turn_approved(
                        graph,
                        config,
                        comment=verdict.comment,
                        target_message_id=target_message_id or None,
                    )
                    return
            if self.on_compliance_violation is not None:
                await self.on_compliance_violation(self.thread_id, self.run_id, payload)
        except asyncio.CancelledError:
            raise
        except Exception:
            logger.warning(
                "回复后后台合规审核或回写失败",
                run_id=self.run_id,
                thread_id=str(self.thread_id),
                target_message_id=target_message_id,
                exc_info=True,
            )

    def _schedule_post_reply_review(
        self,
        *,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        monitor: StreamingComplianceMonitor,
        snapshot: Any,
        incoming_user_message: HumanMessage | None,
    ) -> None:
        """从刚落盘的检查点补齐多轮上下文与完整正文，派发非阻塞后台合规审核任务。"""
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        messages = list(values.get("messages") or [])
        monitor.conversation_history = extract_recent_conversation_history(messages, exclude_current_turn=True)
        latest_ai = latest_assistant_reply(messages)
        if not monitor.full_reply_text and latest_ai is not None:
            fallback_text = extract_message_text(latest_ai.content)
            if fallback_text.strip():
                monitor.feed_answer(str(latest_ai.id or f"msg_{self.run_id}"), fallback_text)
        target_message_id = (
            monitor.active_message_id
            or self._last_streamed_message_id
            or (str(latest_ai.id) if latest_ai and latest_ai.id else "")
        )
        coro = self._run_background_compliance_review(
            graph=graph,
            config=config,
            monitor=monitor,
            target_message_id=target_message_id,
            incoming_user_message=incoming_user_message,
        )
        if self.spawn_background_task is not None:
            self.spawn_background_task(coro)
        else:
            asyncio.create_task(coro)

    async def finalize(
        self,
        graph: CompiledStateGraph,
        config: dict[str, Any],
    ) -> list[RunEvent]:
        """核对持久化中断态并产出 state_update 与 done。"""
        events: list[RunEvent] = []
        snapshot = await graph.aget_state(config)
        self._last_snapshot = snapshot

        pending = extract_pending_interrupt(snapshot)
        if pending is not None:
            self._interrupted = True
            logger.info(
                "SSE 执行流进入 HITL 挂起态",
                run_id=self.run_id,
                thread_id=str(self.thread_id),
                interrupt_id=pending.interrupt_id,
                kind=pending.kind,
            )
            events.append(self._event("interrupt", **pending.model_dump()))

        if snapshot is not None:
            values = snapshot.values if isinstance(snapshot.values, dict) else {}
            next_nodes = list(snapshot.next) if snapshot.next else []
            events.append(
                self._event("state_update", next_nodes=next_nodes, values=serialize_state_values(values))
            )

        end_status = "interrupted" if self._interrupted else "completed"
        logger.info(
            "SSE 执行流结束",
            run_id=self.run_id,
            thread_id=str(self.thread_id),
            status=end_status,
            duration_ms=self._elapsed_ms(),
        )
        fields: DoneFields = {"status": end_status}
        if end_status == "completed":
            values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
            messages = values.get("messages") or []
            duration = turn_duration_ms(latest_user_message(messages))
            fields["duration_ms"] = duration if duration is not None else round(self._elapsed_ms())
            if duration is not None and values.get("review_passed"):
                answer = latest_assistant_reply(messages)
                if answer and answer.id and extract_message_text(answer.content).strip():
                    fields["final_message_id"] = answer.id
        events.append(self._event("done", **fields))
        return events

    def handle_error(self, exc: Exception) -> list[RunEvent]:
        """捕获运行异常并转换为协议约定的精准 error + done 事件对"""
        code, message = classify_execution_error(exc)
        logger.exception(
            "SSE 执行流异常终止",
            run_id=self.run_id,
            thread_id=str(self.thread_id),
            error_code=code,
            duration_ms=self._elapsed_ms(),
        )
        return [
            self._event("error", code=code, message=message),
            self._event("done", status="error"),
        ]

    @staticmethod
    async def _resolve_user_query(graph: CompiledStateGraph, config: dict[str, Any], graph_input: Any) -> str:
        if isinstance(graph_input, dict):
            query = find_latest_user_query(graph_input.get("messages") or [])
            if query:
                return query
        snapshot = await graph.aget_state(config)
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        return find_latest_user_query(values.get("messages") or [])

    async def stream(
        self,
        *,
        graph: CompiledStateGraph,
        graph_input: Any,
        config: dict[str, Any],
        context: AgentRuntimeContext | None = None,
    ) -> AsyncGenerator[RunEvent, None]:
        """模板主流程：启动事件 -> 逐帧直出 -> 输出完毕立刻结束 -> 后台异步审核完整回复与多轮上下文"""
        logger.info("SSE 执行流启动", run_id=self.run_id, thread_id=str(self.thread_id))
        yield self._event("run_start", thread_id=str(self.thread_id))

        incoming_user_message = _extract_incoming_user_message(graph_input)
        monitor: StreamingComplianceMonitor | None = None
        if self.review_strategy is not None:
            user_query = await self._resolve_user_query(graph, config, graph_input)
            monitor = StreamingComplianceMonitor(
                review_strategy=self.review_strategy,
                user_query=user_query,
                context=context,
            )
            self._monitor = monitor

        try:
            raw_stream = graph.astream(
                graph_input,
                config=config,
                context=context,
                stream_mode=["tasks", "messages", "updates"],
                subgraphs=True,
            )
            async with aclosing(raw_stream) as aiter:
                async for namespace, mode, chunk in aiter:
                    for event in self.handle_chunk(namespace, mode, chunk):
                        yield event

            if not self._interrupted:
                await persist_turn_completed(graph, config)

            for event in await self.finalize(graph, config):
                yield event

            if monitor is not None and not self._interrupted:
                self._schedule_post_reply_review(
                    graph=graph,
                    config=config,
                    monitor=monitor,
                    snapshot=self._last_snapshot,
                    incoming_user_message=incoming_user_message,
                )
        except Exception as exc:  # noqa: BLE001
            for event in self.handle_error(exc):
                yield event
        finally:
            self._monitor = None
