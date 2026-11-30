from __future__ import annotations

from collections.abc import AsyncGenerator, Iterator
from dataclasses import dataclass, field
from functools import singledispatchmethod
import json
import time
from typing import Any
from uuid import UUID

from fastapi.sse import ServerSentEvent
from langchain_core.messages import AIMessage, AIMessageChunk, RemoveMessage, ToolMessage
from langgraph.graph.state import CompiledStateGraph

from app.agents.serialization import (
    extract_message_reasoning,
    extract_message_text,
    extract_pending_interrupt,
    extract_progress_text,
    is_internal_message,
    knowledge_sources,
    serialize_state_values,
)
from app.agents.turn_timing import latest_user_message, turn_duration_ms
from app.core.logging import get_logger

logger = get_logger(__name__)
_INTERNAL_MODEL_NODES = {"route_node", "review_node"}


def make_sse(event: str, payload: dict[str, Any]) -> ServerSentEvent:
    """构造符合 docs/protocol.md 约定的标准 ServerSentEvent（保留中文 UTF-8 输出）"""
    return ServerSentEvent(raw_data=json.dumps(payload, ensure_ascii=False), event=event)


def _subgraph_root(namespace: tuple[Any, ...]) -> str | None:
    """提取子图顶层节点名（例如 ('task_agent:3a8d...',) -> 'task_agent'）"""
    if not namespace:
        return None
    return str(namespace[0]).split(":", 1)[0]


def _format_node_label(namespace: tuple[Any, ...], node_name: str | None) -> str | None:
    """将子图命名空间与叶子节点拼为可读阶段名（如 task_agent.model / route_node）"""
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


@dataclass(slots=True)
class GraphStreamTranslator:
    """有状态流式事件适配器（Adapter + Single-Dispatch）：

    负责将单轮 LangGraph 多模式子图流（tasks、messages、updates）翻译为前端协议约定的标准 SSE 事件序列。
    每个方法遵循单一职责与卫语句原则，消除多层嵌套与散落状态。
    """

    run_id: str
    thread_id: UUID
    agent_id: str
    _started_at: float = field(default_factory=time.perf_counter, init=False)
    _interrupted: bool = field(default=False, init=False)
    _seen_tool_calls: set[str] = field(default_factory=set, init=False)
    _seen_tool_results: set[str] = field(default_factory=set, init=False)
    _seen_subgraphs: set[str] = field(default_factory=set, init=False)
    _published_answers: set[str] = field(default_factory=set, init=False)

    def _sse(self, event: str, **fields: Any) -> ServerSentEvent:
        """统一注入 run_id 并编码为标准 SSE 帧"""
        return make_sse(event, {"run_id": self.run_id, **fields})

    def _elapsed_ms(self) -> float:
        return round((time.perf_counter() - self._started_at) * 1000, 1)

    def _on_task(self, namespace: tuple[Any, ...], chunk: dict[str, Any]) -> Iterator[ServerSentEvent]:
        """只发布节点名与任务 ID，避免透传 LangGraph 的内部输入和结果。"""
        name = chunk.get("name")
        task_id = chunk.get("id")
        if not name or not task_id or str(name).startswith("__"):
            return
        node = _format_node_label(namespace, name)
        event = "node_end" if "result" in chunk else "node_start"
        yield self._sse(event, node=node, task_id=str(task_id))

    def handle_chunk(
        self,
        namespace: tuple[Any, ...],
        mode: str,
        chunk: Any,
    ) -> Iterator[ServerSentEvent]:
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
    ) -> Iterator[ServerSentEvent]:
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

        if not isinstance(message_chunk, AIMessageChunk):
            return

        text = extract_message_text(message_chunk.content)
        reasoning = extract_message_reasoning(message_chunk)
        if not text and not reasoning:
            return

        msg_id = str(message_chunk.id or f"msg_{self.run_id}")
        extra = {"reasoning": reasoning} if reasoning else {}
        yield self._sse("token", message_id=msg_id, content=text, provisional=True, **extra)

    def _on_updates_chunk(
        self,
        namespace: tuple[Any, ...],
        chunk: dict[str, Any],
    ) -> Iterator[ServerSentEvent]:
        """处理节点完成增量与中断信号（updates 模式）"""
        for node_name, update in chunk.items():
            if node_name == "__interrupt__":
                self._interrupted = True
                continue
            # 父图收到子图整体历史汇总包时跳过，避免重复扫描子图内部已实时推送的消息
            if not namespace and node_name in self._seen_subgraphs:
                continue
            if isinstance(update, dict):
                for message in update.get("messages") or []:
                    if node_name in _INTERNAL_MODEL_NODES and not isinstance(message, RemoveMessage):
                        continue
                    if is_internal_message(message):
                        continue
                    yield from self._translate_message(message)

    # ---- 3. 消息类型单分派（消除 isinstance 判断链，符合开闭原则）----

    @singledispatchmethod
    def _translate_message(self, _message: Any) -> Iterator[ServerSentEvent]:
        """默认忽略无需推送给前端的消息类型（如 HumanMessage / SystemMessage）"""
        return
        yield  # pragma: no cover

    @_translate_message.register
    def _(self, message: RemoveMessage) -> Iterator[ServerSentEvent]:
        """审核层撤回不合格草稿时，通知前端同步移除已流式渲染的草稿气泡"""
        target_id = str(message.id or "")
        if target_id and target_id in self._published_answers:
            self._published_answers.discard(target_id)
            yield self._sse("message_remove", message_id=target_id)

    @_translate_message.register
    def _(self, message: AIMessage) -> Iterator[ServerSentEvent]:
        """提取并去重推送模型发起的工具调用事件"""
        msg_id = str(message.id or f"msg_{self.run_id}")
        content = extract_message_text(message.content)
        if content.strip() and not message.tool_calls and msg_id not in self._published_answers:
            self._published_answers.add(msg_id)
            yield self._sse("answer", message_id=msg_id, content=content)

        for tool_call in message.tool_calls or []:
            tc_id = str(tool_call.get("id") or "")
            if not tc_id or tc_id in self._seen_tool_calls:
                continue

            self._seen_tool_calls.add(tc_id)
            tc_name = str(tool_call.get("name") or "")
            raw_args = tool_call.get("args")
            if tc_name == "report_progress":
                text = extract_progress_text(raw_args)
                if text:
                    yield self._sse("progress", message_id=msg_id, progress_id=tc_id, text=text)
                continue
            logger.info(
                "Agent 发起工具调用",
                run_id=self.run_id,
                agent_id=self.agent_id,
                tool_name=tc_name,
                tool_call_id=tc_id,
            )
            yield self._sse(
                "tool_call",
                message_id=msg_id,
                tool_call_id=tc_id,
                name=tc_name,
                args=raw_args if isinstance(raw_args, dict) else {},
            )

    @_translate_message.register
    def _(self, message: ToolMessage) -> Iterator[ServerSentEvent]:
        """提取并去重推送工具执行结果事件"""
        if message.name == "report_progress":
            return
        tc_id = str(message.tool_call_id or "")
        dedup_key = str(message.id or tc_id)
        if not dedup_key or dedup_key in self._seen_tool_results:
            return

        self._seen_tool_results.add(dedup_key)
        yield self._sse(
            "tool_result",
            tool_call_id=tc_id,
            name=str(message.name or ""),
            output=extract_message_text(message.content),
            sources=[source.model_dump() for source in knowledge_sources(message)],
            is_error=message.status == "error",
        )

    # ---- 4. 收尾快照与异常转换 ----

    async def finalize(
        self,
        graph: CompiledStateGraph,
        config: dict[str, Any],
    ) -> list[ServerSentEvent]:
        """核对持久化中断态并产出 state_update 与 done"""
        events: list[ServerSentEvent] = []
        snapshot = await graph.aget_state(config)

        pending = extract_pending_interrupt(snapshot)
        if pending is not None:
            self._interrupted = True
            logger.info(
                "SSE 执行流进入 HITL 挂起态",
                run_id=self.run_id,
                thread_id=str(self.thread_id),
                agent_id=self.agent_id,
                interrupt_id=pending.interrupt_id,
                kind=pending.kind,
            )
            events.append(self._sse("interrupt", **pending.model_dump()))

        if snapshot is not None:
            values = snapshot.values if isinstance(snapshot.values, dict) else {}
            next_nodes = list(snapshot.next) if snapshot.next else []
            events.append(
                self._sse(
                    "state_update",
                    next_nodes=next_nodes,
                    values=serialize_state_values(values),
                )
            )

        end_status = "interrupted" if self._interrupted else "completed"
        logger.info(
            "SSE 执行流结束",
            run_id=self.run_id,
            thread_id=str(self.thread_id),
            agent_id=self.agent_id,
            status=end_status,
            duration_ms=self._elapsed_ms(),
        )
        fields: dict[str, Any] = {"status": end_status}
        if end_status == "completed":
            values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
            user_message = latest_user_message(values.get("messages") or [])
            duration = turn_duration_ms(user_message)
            fields["duration_ms"] = duration if duration is not None else round(self._elapsed_ms())
        events.append(self._sse("done", **fields))
        return events

    def handle_error(self, exc: Exception) -> list[ServerSentEvent]:
        """捕获运行异常并转换为协议约定的 error + done 事件对"""
        logger.exception(
            "SSE 执行流异常终止",
            run_id=self.run_id,
            thread_id=str(self.thread_id),
            agent_id=self.agent_id,
            duration_ms=self._elapsed_ms(),
        )
        return [
            self._sse(
                "error",
                code="AGENT_EXECUTION_ERROR",
                message="本次回复未能完成，请重试。",
            ),
            self._sse("done", status="error"),
        ]

    async def stream(
        self,
        *,
        graph: CompiledStateGraph,
        graph_input: Any,
        config: dict[str, Any],
        context: Any = None,
    ) -> AsyncGenerator[ServerSentEvent, None]:
        """模板主流程：启动事件 -> 逐帧翻译 -> 快照收尾 / 异常兜底"""
        logger.info(
            "SSE 执行流启动",
            run_id=self.run_id,
            thread_id=str(self.thread_id),
            agent_id=self.agent_id,
        )
        yield self._sse("run_start", thread_id=str(self.thread_id))

        try:
            async for namespace, mode, chunk in graph.astream(
                graph_input,
                config=config,
                context=context,
                stream_mode=["tasks", "messages", "updates"],
                subgraphs=True,
            ):
                for event in self.handle_chunk(namespace, mode, chunk):
                    yield event

            for event in await self.finalize(graph, config):
                yield event
        except Exception as exc:  # noqa: BLE001
            for event in self.handle_error(exc):
                yield event


async def translate_graph_stream(
    *,
    graph: CompiledStateGraph,
    graph_input: Any,
    config: dict[str, Any],
    context: Any = None,
    run_id: str,
    thread_id: UUID,
    agent_id: str,
) -> AsyncGenerator[ServerSentEvent, None]:
    """对外门面函数：为当次请求创建隔离的 GraphStreamTranslator 实例并产出标准 SSE 流"""
    translator = GraphStreamTranslator(run_id=run_id, thread_id=thread_id, agent_id=agent_id)
    async for event in translator.stream(
        graph=graph,
        graph_input=graph_input,
        config=config,
        context=context,
    ):
        yield event
