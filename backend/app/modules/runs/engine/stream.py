# 将 LangGraph 的任务、增量消息和状态更新映射为公开事件。回复正文实时直出前端，并旁路并行送审，命中违规立即中断并下发告警卡片。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio
from collections.abc import AsyncGenerator, Iterator  # 引入供本文件共用的 AsyncGenerator、Iterator。
from contextlib import aclosing, suppress
from dataclasses import dataclass, field  # 引入供本文件共用的 dataclass、field。
from functools import singledispatchmethod  # 引入 singledispatchmethod，供下文使用。
import re
import time  # 读取计时器或系统时钟。
from typing import Any  # 引入 Any，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain_core.messages import AIMessage, AIMessageChunk, RemoveMessage, ToolMessage  # 识别或构造模型消息，并识别或构造工具执行结果。
from langgraph.graph.state import CompiledStateGraph  # 引入 CompiledStateGraph，供下文使用。

from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm.registry import ModelNotFoundError
from app.infra.model_quota import is_free_tier_exhausted_error

from ..events import DoneFields, RunEvent, RunEventName
from .checkpoint_writer import persist_compliance_violation, persist_turn_approved
from .compliance_monitor import StreamingComplianceMonitor
from .router import find_latest_user_query
from .serialization import (  # 从 .serialization 引入下面这组依赖。
    extract_message_reasoning,  # 补全当前多行表达式的组成项。
    extract_message_text,  # 补全当前多行表达式的组成项。
    extract_pending_interrupt,  # 补全当前多行表达式的组成项。
    extract_progress_text,  # 补全当前多行表达式的组成项。
    is_internal_message,  # 补全当前多行表达式的组成项。
    knowledge_sources,  # 补全当前多行表达式的组成项。
    serialize_state_values,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from .state import AgentRuntimeContext
from .strategies import ReviewStrategy
from .turn_timing import latest_assistant_reply, latest_user_message, turn_duration_ms

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_INTERNAL_MODEL_NODES = {"route_node", "review_node"}  # 设置_INTERNAL_MODEL_NODES。
_SECRET_TOKEN_RE = re.compile(r"\b(?:sk|Bearer)\s*[-_:]?\s*[A-Za-z0-9._-]{8,}", re.IGNORECASE)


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


def _subgraph_root(namespace: tuple[Any, ...]) -> str | None:  # 声明 _subgraph_root 入口，具体输入和返回值由签名约束。
    """提取子图顶层节点名（例如 ('normal:3a8d...',) -> 'normal'）"""
    if not namespace:  # 仅当条件成立时执行：未满足namespace。
        return None  # 返回空值。
    return str(namespace[0]).split(":", 1)[0]  # 返回split 的结果中指定的项。


def _format_node_label(namespace: tuple[Any, ...], node_name: str | None) -> str | None:  # 声明 _format_node_label 入口，具体输入和返回值由签名约束。
    """将子图命名空间与叶子节点拼为可读阶段名（如 normal.model / route_node）"""
    if not node_name:  # 仅当条件成立时执行：未满足node_name。
        return None  # 返回空值。
    parent = _subgraph_root(namespace)  # _subgraph_root 的结果，结果存入parent。
    if parent and node_name != parent:  # 仅当条件成立时执行：parent且node_name不同于parent。
        return f"{parent}.{node_name}"  # 返回带运行值的文本。
    return str(node_name)  # 返回转换为字符串。


def _has_nostream_tag(metadata: Any) -> bool:  # 声明 _has_nostream_tag 入口，具体输入和返回值由签名约束。
    """判断当前模型分片是否携带内部静默标签 nostream"""
    if not isinstance(metadata, dict):  # 仅当条件成立时执行：未满足isinstance 的结果。
        return False  # 返回假。
    tags = metadata.get("tags")  # 查找指定键并允许按默认值处理缺失，结果存入tags。
    return isinstance(tags, (list, tuple, set)) and "nostream" in tags  # 返回isinstance 的结果且「nostream」属于tags。


@dataclass(slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class GraphStreamTranslator:  # 把 LangGraph 原始输出投影成稳定的浏览器 SSE 协议，并协调并行合规监护。
    """有状态流式事件适配器（Adapter + Single-Dispatch）：

    负责将单轮 LangGraph 多模式子图流（tasks、messages、updates）实时翻译为前端协议约定的公开事件序列，
    同时将流式回复副本旁路送入并行合规监护器，命中违规时立即中断生成并下发违规卡片信号。
    """

    run_id: str  # 声明执行尝试 ID的类型约束。
    thread_id: UUID  # 声明会话 ID的类型约束。
    review_strategy: ReviewStrategy | None = None
    _started_at: float = field(default_factory=time.perf_counter, init=False)  # 为_started_at调用 field 处理当前值。
    _interrupted: bool = field(default=False, init=False)  # 为_interrupted调用 field 处理当前值。
    _seen_tool_calls: set[str] = field(default_factory=set, init=False)  # 为_seen_tool_calls调用 field 处理当前值。
    _seen_tool_results: set[str] = field(default_factory=set, init=False)  # 为_seen_tool_results调用 field 处理当前值。
    _seen_subgraphs: set[str] = field(default_factory=set, init=False)  # 为_seen_subgraphs调用 field 处理当前值。
    _published_answers: set[str] = field(default_factory=set, init=False)  # 为_published_answers调用 field 处理当前值。
    _last_streamed_message_id: str | None = field(default=None, init=False)
    _monitor: StreamingComplianceMonitor | None = field(default=None, init=False)

    def _event(self, event: RunEventName, **fields: Any) -> RunEvent:  # 声明 _event 入口，具体输入和返回值由签名约束。
        """为公开事件附加执行标识"""
        return RunEvent(event, {"run_id": self.run_id, **fields})  # 返回创建 RunEvent 实例。

    def _elapsed_ms(self) -> float:  # 声明 _elapsed_ms 入口，具体输入和返回值由签名约束。
        return round((time.perf_counter() - self._started_at) * 1000, 1)  # 返回round 的结果。

    def _on_task(self, namespace: tuple[Any, ...], chunk: dict[str, Any]) -> Iterator[RunEvent]:  # 声明 _on_task 入口，具体输入和返回值由签名约束。
        """只发布节点名与任务 ID，避免透传 LangGraph 的内部输入和结果。"""
        name = chunk.get("name")  # 查找指定键并允许按默认值处理缺失，结果存入name。
        task_id = chunk.get("id")  # 查找指定键并允许按默认值处理缺失，结果存入图任务 ID。
        if not name or not task_id or str(name).startswith("__"):  # 仅当条件成立时执行：未满足name或未满足图任务 ID或startswith 的结果。
            return  # 提前退出本步骤并保留既有结果。
        node = _format_node_label(namespace, name)  # _format_node_label 的结果，结果存入node。
        event = "node_end" if "result" in chunk else "node_start"  # 按当前条件为event选择对应值。
        yield self._event(event, node=node, task_id=str(task_id))  # 向上游逐条交付产生的数据或事件。

    # 根据 stream_mode 分派到对应适配逻辑。记录子图名称，用于过滤父图重复汇总。
    def handle_chunk(  # 根据 stream_mode 分派到对应适配逻辑。记录子图名称，用于过滤父图重复汇总。
        self,  # 由 Python 传入当前实例。
        namespace: tuple[Any, ...],  # 接收参数 namespace，类型由签名约束。
        mode: str,  # 接收参数 mode，类型由签名约束。
        chunk: Any,  # 接收参数 chunk，类型由签名约束。
    ) -> Iterator[RunEvent]:  # 使用Iterator作为当前表达式的输入。
        """按流模式路由单帧事件"""
        subgraph_name = _subgraph_root(namespace)  # _subgraph_root 的结果，结果存入subgraph_name。
        if subgraph_name:  # 仅当条件成立时执行：subgraph_name。
            self._seen_subgraphs.add(subgraph_name)  # 把当前对象纳入会话或集合。

        if mode == "tasks" and isinstance(chunk, dict):  # 仅当条件成立时执行：mode等于「tasks」且isinstance 的结果。
            yield from self._on_task(namespace, chunk)  # 向上游逐条交付产生的数据或事件。
        elif mode == "messages":  # 仅当条件成立时执行：mode等于「messages」。
            yield from self._on_messages_chunk(namespace, chunk)  # 向上游逐条交付产生的数据或事件。
        elif mode == "updates" and isinstance(chunk, dict):  # 仅当条件成立时执行：mode等于「updates」且isinstance 的结果。
            yield from self._on_updates_chunk(namespace, chunk)  # 向上游逐条交付产生的数据或事件。

    # 实时向前端推送逐 Token 增量，同时旁路复制一份给并行合规监护器；路由和审核等内部模型输出在这里隔离。
    def _on_messages_chunk(
        self,  # 由 Python 传入当前实例。
        namespace: tuple[Any, ...],  # 接收参数 namespace，类型由签名约束。
        chunk: tuple[Any, Any],  # 接收参数 chunk，类型由签名约束。
    ) -> Iterator[RunEvent]:  # 使用Iterator作为当前表达式的输入。
        """处理逐 Token 增量分片（messages 模式）"""
        message_chunk, metadata = chunk  # 设置(message_chunk, metadata)。
        node = metadata.get("langgraph_node") if isinstance(metadata, dict) else None  # 按当前条件为node选择对应值。
        if (
            _has_nostream_tag(metadata)
            or node in _INTERNAL_MODEL_NODES
            or _subgraph_root(namespace) in _INTERNAL_MODEL_NODES
            or is_internal_message(message_chunk)
        ):
            return

        if not isinstance(message_chunk, AIMessageChunk) or getattr(message_chunk, "tool_call_chunks", None):
            return

        text = extract_message_text(message_chunk.content)  # 规范化消息的可见文本，结果存入text。
        reasoning = extract_message_reasoning(message_chunk)  # extract_message_reasoning 的结果，结果存入reasoning。
        if not text and not reasoning:  # 仅当条件成立时执行：未满足text且未满足reasoning。
            return  # 提前退出本步骤并保留既有结果。

        msg_id = str(message_chunk.id or f"msg_{self.run_id}")  # 转换为字符串，结果存入msg_id。
        self._last_streamed_message_id = msg_id
        if self._monitor is not None and text:
            self._monitor.feed_token(msg_id, text)
        extra = {"reasoning": reasoning} if reasoning else {}  # 按当前条件为extra选择对应值。
        yield self._event("token", message_id=msg_id, content=text, provisional=False, **extra)  # 实时直出前端。

    # 从节点完成的消息中提取正文、进度和工具事件，过滤控制消息及重复的子图汇总。
    def _on_updates_chunk(  # 从节点完成的消息中提取正文、进度和工具事件，过滤控制消息及重复的子图汇总。
        self,  # 由 Python 传入当前实例。
        namespace: tuple[Any, ...],  # 接收参数 namespace，类型由签名约束。
        chunk: dict[str, Any],  # 接收参数 chunk，类型由签名约束。
    ) -> Iterator[RunEvent]:  # 使用Iterator作为当前表达式的输入。
        """处理节点完成增量与中断信号（updates 模式）"""
        for node_name, update in chunk.items():  # 逐项处理items 的结果中的 有序元组。
            if node_name == "__interrupt__":  # 仅当条件成立时执行：node_name等于「__interrupt__」。
                self._interrupted = True  # 记录本段流需要以 HITL 挂起状态结束。
                continue  # 结束当前项的处理并检查下一项。
            if not namespace and node_name in self._seen_subgraphs:  # 跳过父图重复汇总包。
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

    # ---- 3. 消息类型单分派（消除 isinstance 判断链，符合开闭原则）----

    @singledispatchmethod  # 由 singledispatchmethod 为下方定义注册运行行为。
    def _translate_message(self, _message: Any) -> Iterator[RunEvent]:  # 声明 _translate_message 入口，具体输入和返回值由签名约束。
        """默认忽略无需推送给前端的消息类型（如 HumanMessage / SystemMessage）"""
        return  # 提前退出本步骤并保留既有结果。
        yield  # pragma: no cover

    @_translate_message.register  # 由 _translate_message.register 为下方定义注册运行行为。
    def _(self, message: RemoveMessage) -> Iterator[RunEvent]:  # 声明 _ 入口，具体输入和返回值由签名约束。
        """撤回草稿时通知前端同步移除已流式渲染的草稿气泡"""
        target_id = str(message.id or "")  # 转换为字符串，结果存入target_id。
        if target_id and target_id in self._published_answers:  # 仅当条件成立时执行：target_id且target_id属于当前实例的 _published_answers。
            self._published_answers.discard(target_id)  # 调用 discard 处理当前值。
            yield self._event("message_remove", message_id=target_id)  # 向上游逐条交付产生的数据或事件。

    @_translate_message.register  # 由 _translate_message.register 为下方定义注册运行行为。
    def _(self, message: AIMessage) -> Iterator[RunEvent]:  # 声明 _ 入口，具体输入和返回值由签名约束。
        """提取并去重推送模型发起的工具调用与完整正文事件"""
        msg_id = str(message.id or f"msg_{self.run_id}")  # 转换为字符串，结果存入msg_id。
        content = extract_message_text(message.content)  # 规范化消息的可见文本，结果存入正文内容。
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

    @_translate_message.register  # 由 _translate_message.register 为下方定义注册运行行为。
    def _(self, message: ToolMessage) -> Iterator[RunEvent]:  # 声明 _ 入口，具体输入和返回值由签名约束。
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

    # ---- 4. 并行流控竞速与收尾快照 ----

    async def _consume_monitored_stream(
        self,
        aiter: AsyncGenerator[tuple[tuple[Any, ...], str, Any], None],
        monitor: StreamingComplianceMonitor,
    ) -> AsyncGenerator[RunEvent, None]:
        """边消费主图流边与并行合规信号竞速，一旦违规立即取消挂起的 next() 并退出流。"""
        violation_waiter = asyncio.create_task(monitor.violation_event.wait())
        try:
            while True:
                next_chunk_task = asyncio.create_task(anext(aiter))
                done, _ = await asyncio.wait(
                    {next_chunk_task, violation_waiter},
                    return_when=asyncio.FIRST_COMPLETED,
                )
                if violation_waiter in done:
                    if not next_chunk_task.done():
                        next_chunk_task.cancel()
                        with suppress(asyncio.CancelledError, StopAsyncIteration):
                            await next_chunk_task
                    return
                try:
                    namespace, mode, chunk = next_chunk_task.result()
                except StopAsyncIteration:
                    return
                for event in self.handle_chunk(namespace, mode, chunk):
                    if monitor.is_violated:
                        return
                    yield event
        finally:
            if not violation_waiter.done():
                violation_waiter.cancel()
                with suppress(asyncio.CancelledError):
                    await violation_waiter

    async def _settle_compliance(
        self,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        monitor: StreamingComplianceMonitor | None,
    ) -> RunEvent | None:
        """流结束后完成合规收口核验，落盘违规卡片或放行标记。"""
        if self._interrupted:
            return None
        if monitor is None:
            await persist_turn_approved(graph, config)
            return None
        verdict = monitor.violation if monitor.is_violated else await monitor.finalize_check()
        if monitor.violation is not None:
            payload = await persist_compliance_violation(
                graph,
                config,
                verdict=monitor.violation,
                target_message_id=monitor.active_message_id or self._last_streamed_message_id or "",
            )
            return self._event("compliance_violation", **payload)
        await persist_turn_approved(graph, config, comment=verdict.comment if verdict else "")
        return None

    async def finalize(
        self,
        graph: CompiledStateGraph,
        config: dict[str, Any],
    ) -> list[RunEvent]:
        """核对持久化中断态并产出 state_update 与 done"""
        events: list[RunEvent] = []
        snapshot = await graph.aget_state(config)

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
        """模板主流程：启动事件 -> 逐帧直出 + 并行合规监护 -> 合规收口 -> 快照收尾"""
        logger.info("SSE 执行流启动", run_id=self.run_id, thread_id=str(self.thread_id))
        yield self._event("run_start", thread_id=str(self.thread_id))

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
                if monitor is None:
                    async for namespace, mode, chunk in aiter:
                        for event in self.handle_chunk(namespace, mode, chunk):
                            yield event
                else:
                    async for event in self._consume_monitored_stream(aiter, monitor):
                        yield event

            if violation_event := await self._settle_compliance(graph, config, monitor):
                yield violation_event
            for event in await self.finalize(graph, config):
                yield event
        except Exception as exc:  # noqa: BLE001
            for event in self.handle_error(exc):
                yield event
        finally:
            if monitor is not None:
                await monitor.aclose()
            self._monitor = None
