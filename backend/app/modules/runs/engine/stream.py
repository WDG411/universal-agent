# 将 LangGraph 的任务、增量消息和状态更新映射为公开事件。回复正文实时直出前端，并旁路并行送审，命中违规立即中断并下发告警卡片。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio
from collections.abc import AsyncGenerator, Iterator  # 引入供本文件共用的 AsyncGenerator、Iterator。
from contextlib import aclosing, suppress
from dataclasses import dataclass, field  # 引入供本文件共用的 dataclass、field。
from functools import singledispatchmethod  # 引入 singledispatchmethod，供下文使用。
import time  # 读取计时器或系统时钟。
from typing import Any  # 引入 Any，供下文使用。
from uuid import UUID, uuid4  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain_core.messages import AIMessage, AIMessageChunk, BaseMessage, RemoveMessage, ToolMessage  # 识别或构造模型消息，并识别或构造工具执行结果。
from langgraph.graph.state import CompiledStateGraph  # 引入 CompiledStateGraph，供下文使用。

from .compliance_monitor import StreamingComplianceMonitor, build_violation_notice
from .router import find_latest_user_query
from .schemas import ReviewDecision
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
from .turn_timing import complete_turn_message, latest_assistant_reply, latest_user_message, turn_duration_ms
from app.core.logging import get_logger  # 获取结构化日志器。

from ..events import DoneFields, RunEvent, RunEventName

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_INTERNAL_MODEL_NODES = {"route_node", "review_node"}  # 设置_INTERNAL_MODEL_NODES。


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
        # 同时检查节点、子图、消息标记和流式标签，避免意图和审核的结构化输出进入可见流。
        node = metadata.get("langgraph_node") if isinstance(metadata, dict) else None  # 按当前条件为node选择对应值。
        if (  # 仅当条件成立时执行：_has_nostream_tag 的结果或node属于_INTERNAL_MODEL_NODES或_subgraph_root 的结果属于_…。
            _has_nostream_tag(metadata)  # 使用metadata作为当前表达式的输入。
            or node in _INTERNAL_MODEL_NODES  # 以前述条件或该备选条件决定分支。
            or _subgraph_root(namespace) in _INTERNAL_MODEL_NODES  # 以前述条件或该备选条件决定分支。
            or is_internal_message(message_chunk)  # 以前述条件或该备选条件决定分支。
        ):  # 结束参数声明，进入函数体。
            return  # 提前退出本步骤并保留既有结果。

        if not isinstance(message_chunk, AIMessageChunk):  # 仅当条件成立时执行：未满足isinstance 的结果。
            return  # 提前退出本步骤并保留既有结果。
        # 工具调用分片由 updates 阶段的 tool_call 事件承接，不混入正文流。
        if getattr(message_chunk, "tool_call_chunks", None):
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
            # 父图收到子图整体历史汇总包时跳过，避免重复扫描子图内部已实时推送的消息
            if not namespace and node_name in self._seen_subgraphs:  # 仅当条件成立时执行：未满足namespace且node_name属于当前实例的 _seen_subgraphs。
                continue  # 结束当前项的处理并检查下一项。
            if isinstance(update, dict):  # 仅当条件成立时执行：isinstance 的结果。
                if not namespace and node_name == "route_node":
                    if self._monitor is not None and (branch := update.get("response_branch")) in ("chitchat", "normal"):
                        self._monitor.set_branch(branch)
                    if title := update.get("suggested_title"):
                        yield self._event("thread_title", thread_id=str(self.thread_id), title=title)  # 向上游逐条交付产生的数据或事件。
                for message in update.get("messages") or []:  # 逐项处理查找指定键并允许按默认值处理缺失或有序列表中的 消息正文。
                    if node_name == "route_node":
                        continue  # 结束当前项的处理并检查下一项。
                    if node_name == "review_node" and not isinstance(message, (RemoveMessage, AIMessage)):
                        continue  # 结束当前项的处理并检查下一项。
                    if is_internal_message(message):  # 仅当条件成立时执行：is_internal_message 的结果。
                        continue  # 结束当前项的处理并检查下一项。
                    yield from self._translate_message(message)  # 向上游逐条交付产生的数据或事件。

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
        # 完整无工具调用的模型消息才有资格成为正文，避免把调用工具前的文字写入回答。
        if content.strip() and not message.tool_calls and msg_id not in self._published_answers:
            self._published_answers.add(msg_id)  # 把当前对象纳入会话或集合。
            self._last_streamed_message_id = msg_id
            if self._monitor is not None:
                self._monitor.feed_answer(msg_id, content)
            yield self._event("answer", message_id=msg_id, content=content)  # 向上游逐条交付产生的数据或事件。

        for tool_call in message.tool_calls or []:  # 逐项处理消息正文的 tool_calls或有序列表中的 tool_call。
            tc_id = str(tool_call.get("id") or "")  # 转换为字符串，结果存入tc_id。
            if not tc_id or tc_id in self._seen_tool_calls:  # 仅当条件成立时执行：未满足tc_id或tc_id属于当前实例的 _seen_tool_calls。
                continue  # 结束当前项的处理并检查下一项。

            self._seen_tool_calls.add(tc_id)  # 把当前对象纳入会话或集合。
            tc_name = str(tool_call.get("name") or "")  # 转换为字符串，结果存入tc_name。
            raw_args = tool_call.get("args")  # 查找指定键并允许按默认值处理缺失，结果存入raw_args。
            # 进度工具有独立事件类型，前端将它放入可折叠的执行过程。
            if tc_name == "report_progress":  # 仅当条件成立时执行：tc_name等于「report_progress」。
                text = extract_progress_text(raw_args)  # extract_progress_text 的结果，结果存入text。
                if text:  # 仅当条件成立时执行：text。
                    yield self._event("progress", message_id=msg_id, progress_id=tc_id, text=text)  # 向上游逐条交付产生的数据或事件。
                continue  # 结束当前项的处理并检查下一项。
            logger.info(  # 记录关键运行进展。
                "Agent 发起工具调用",  # 提供当前调用所需的文本或标识。
                run_id=self.run_id,  # 提供执行尝试 ID。
                tool_name=tc_name,  # 为调用传入 tool_name。
                tool_call_id=tc_id,  # 为调用传入 tool_call_id。
            )  # 结束参数声明，进入函数体。
            yield self._event(  # 向上游逐条交付产生的数据或事件。
                "tool_call",  # 提供当前调用所需的文本或标识。
                message_id=msg_id,  # 为调用传入 message_id。
                tool_call_id=tc_id,  # 为调用传入 tool_call_id。
                name=tc_name,  # 为调用传入 name。
                args=raw_args if isinstance(raw_args, dict) else {},  # 提供调用参数。
            )  # 结束 self._event 的参数列表。

    @_translate_message.register  # 由 _translate_message.register 为下方定义注册运行行为。
    def _(self, message: ToolMessage) -> Iterator[RunEvent]:  # 声明 _ 入口，具体输入和返回值由签名约束。
        """提取并去重推送工具执行结果事件"""
        if message.name == "report_progress":  # 仅当条件成立时执行：消息正文的 name等于「report_progress」。
            return  # 提前退出本步骤并保留既有结果。
        tc_id = str(message.tool_call_id or "")  # 转换为字符串，结果存入tc_id。
        # 消息 ID 缺失时用调用 ID 去重，使同一工具结果通过不同图层上报时只展示一次。
        dedup_key = str(message.id or tc_id)  # 转换为字符串，结果存入dedup_key。
        if not dedup_key or dedup_key in self._seen_tool_results:  # 仅当条件成立时执行：未满足dedup_key或dedup_key属于当前实例的 _seen_tool_results。
            return  # 提前退出本步骤并保留既有结果。

        self._seen_tool_results.add(dedup_key)  # 把当前对象纳入会话或集合。
        output_text = extract_message_text(message.content)
        if self._monitor is not None:
            self._monitor.add_tool_context(str(message.name or ""), output_text)
        yield self._event(  # 向上游逐条交付产生的数据或事件。
            "tool_result",  # 提供当前调用所需的文本或标识。
            tool_call_id=tc_id,  # 为调用传入 tool_call_id。
            name=str(message.name or ""),  # 为调用传入 name。
            output=output_text,  # 为调用传入 output。
            sources=[source.model_dump() for source in knowledge_sources(message)],  # 提供命中片段的来源快照。
            is_error=message.status == "error",  # 为调用传入 is_error。
        )  # 结束 self._event 的参数列表。

    # ---- 4. 并行合规拦截持久化与收尾快照 ----

    async def _persist_compliance_violation(
        self,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        verdict: ReviewDecision,
    ) -> RunEvent:
        """将违规拦截落盘到检查点（移除违规原文，写入违规卡片占位），并构造下发给前端的合规违规事件。"""
        violated_rules, notice = build_violation_notice(verdict)
        blocked_id = f"compliance_blocked_{uuid4().hex[:12]}"
        target_msg_id = (
            (self._monitor.active_message_id if self._monitor else None)
            or self._last_streamed_message_id
            or ""
        )

        snapshot = await graph.aget_state(config)
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        messages: list[BaseMessage] = list(values.get("messages") or [])

        patch_messages: list[BaseMessage] = []
        latest_ai = latest_assistant_reply(messages)
        removed_ids: set[str] = set()
        if latest_ai is not None and latest_ai.id:
            patch_messages.append(RemoveMessage(id=latest_ai.id))
            removed_ids.add(str(latest_ai.id))
            if not target_msg_id:
                target_msg_id = str(latest_ai.id)
        if target_msg_id and target_msg_id not in removed_ids and any(
            getattr(m, "id", None) == target_msg_id for m in messages
        ):
            patch_messages.append(RemoveMessage(id=target_msg_id))

        patch_messages.append(
            AIMessage(
                id=blocked_id,
                content="",
                additional_kwargs={
                    "compliance_violation": {
                        "violated_rules": violated_rules,
                        "reason": verdict.comment,
                        "notice": notice,
                    },
                },
            )
        )
        completed_turn = complete_turn_message(messages)
        if completed_turn is not None:
            patch_messages.append(completed_turn)

        if hasattr(graph, "aupdate_state"):
            await graph.aupdate_state(
                config,
                {
                    "messages": patch_messages,
                    "review_passed": False,
                    "review_comment": verdict.comment,
                    "review_violated_rules": violated_rules,
                    "review_feedback_msg_id": "",
                },
            )

        return self._event(
            "compliance_violation",
            message_id=target_msg_id,
            blocked_message_id=blocked_id,
            violated_rules=violated_rules,
            reason=verdict.comment,
            notice=notice,
        )

    async def _persist_turn_approved(
        self,
        graph: CompiledStateGraph,
        config: dict[str, Any],
        comment: str = "",
    ) -> None:
        """合规放行后在检查点写入本轮耗时与 review_passed=True。"""
        if not hasattr(graph, "aupdate_state"):
            return
        snapshot = await graph.aget_state(config)
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        messages: list[BaseMessage] = list(values.get("messages") or [])
        update: dict[str, Any] = {
            "review_passed": True,
            "review_violated_rules": [],
            "review_feedback_msg_id": "",
        }
        if comment:
            update["review_comment"] = comment
        completed_turn = complete_turn_message(messages)
        if completed_turn is not None:
            update["messages"] = [completed_turn]
        await graph.aupdate_state(config, update)

    # 以持久化快照为准确认是否进入 HITL，并发布状态与 done。完成时包含本轮耗时。
    async def finalize(  # 以持久化快照为准确认是否进入 HITL，并发布状态与 done。完成时包含本轮耗时。
        self,  # 由 Python 传入当前实例。
        graph: CompiledStateGraph,  # 传入已编译主图。
        config: dict[str, Any],  # 传入执行配置。
    ) -> list[RunEvent]:  # 使用list作为当前表达式的输入。
        """核对持久化中断态并产出 state_update 与 done"""
        events: list[RunEvent] = []  # 设置events并声明其类型。
        snapshot = await graph.aget_state(config)  # 等待aget_state 的结果，结果存入snapshot。

        pending = extract_pending_interrupt(snapshot)  # 从持久状态中提取未决的人机交互，结果存入尚未处理的中断。
        if pending is not None:  # 仅当条件成立时执行：尚未处理的中断不指向空值。
            self._interrupted = True  # 记录本段流需要以 HITL 挂起状态结束。
            logger.info(  # 记录关键运行进展。
                "SSE 执行流进入 HITL 挂起态",  # 提供当前调用所需的文本或标识。
                run_id=self.run_id,  # 提供执行尝试 ID。
                thread_id=str(self.thread_id),  # 提供会话 ID。
                interrupt_id=pending.interrupt_id,  # 提供待恢复中断 ID。
                kind=pending.kind,  # 提供类型标识。
            )  # 结束参数声明，进入函数体。
            # 恢复需要的是检查点里仍然未决的中断 ID，不能仅凭增量事件判断可恢复的请求。
            events.append(self._event("interrupt", **pending.model_dump()))  # 把当前项追加到末尾。

        if snapshot is not None:  # 仅当条件成立时执行：snapshot不指向空值。
            values = snapshot.values if isinstance(snapshot.values, dict) else {}  # 按当前条件为values选择对应值。
            next_nodes = list(snapshot.next) if snapshot.next else []  # 按当前条件为next_nodes选择对应值。
            events.append(  # 把当前项追加到末尾。
                self._event(  # 使用当前实例作为当前表达式的输入。
                    "state_update",  # 提供当前调用所需的文本或标识。
                    next_nodes=next_nodes,  # 为调用传入 next_nodes。
                    values=serialize_state_values(values),  # 为调用传入 values。
                )  # 结束 self._event 的参数列表。
            )  # 结束参数声明，进入函数体。

        end_status = "interrupted" if self._interrupted else "completed"  # 按当前条件为end_status选择对应值。
        logger.info(  # 记录关键运行进展。
            "SSE 执行流结束",  # 提供当前调用所需的文本或标识。
            run_id=self.run_id,  # 提供执行尝试 ID。
            thread_id=str(self.thread_id),  # 提供会话 ID。
            status=end_status,  # 提供当前状态。
            duration_ms=self._elapsed_ms(),  # 为调用传入 duration_ms。
        )  # 结束参数声明，进入函数体。
        fields: DoneFields = {"status": end_status}
        if end_status == "completed":  # 仅当条件成立时执行：end_status等于「completed」。
            values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}  # 按当前条件为values选择对应值。
            messages = values.get("messages") or []
            user_message = latest_user_message(messages)
            # 优先读取持久化的轮次耗时，使跨 HITL 恢复的多段运行共享一条最终耗时。
            duration = turn_duration_ms(user_message)  # turn_duration_ms 的结果，结果存入duration。
            fields["duration_ms"] = duration if duration is not None else round(self._elapsed_ms())  # 按当前条件为fields['duration_ms']选择对应值。
            if duration is not None and values.get("review_passed"):
                answer = latest_assistant_reply(messages)
                if answer and answer.id and extract_message_text(answer.content).strip():
                    fields["final_message_id"] = answer.id
        events.append(self._event("done", **fields))  # 把当前项追加到末尾。
        return events  # 返回events。

    # 把 SDK 或执行异常收敛为用户可读的 error 和终态，异常堆栈只写后端日志。
    def handle_error(self, exc: Exception) -> list[RunEvent]:  # 把 SDK 或执行异常收敛为用户可读的 error 和终态，异常堆栈只写后端日志。
        """捕获运行异常并转换为协议约定的 error + done 事件对"""
        logger.exception(  # 记录异常及调用栈。
            "SSE 执行流异常终止",  # 提供当前调用所需的文本或标识。
            run_id=self.run_id,  # 提供执行尝试 ID。
            thread_id=str(self.thread_id),  # 提供会话 ID。
            duration_ms=self._elapsed_ms(),  # 为调用传入 duration_ms。
        )  # 结束参数声明，进入函数体。
        return [  # 返回有序列表。
            self._event(  # 为返回值组装当前分项。
                "error",  # 提供当前调用所需的文本或标识。
                code="AGENT_EXECUTION_ERROR",  # 为调用传入 code。
                message="本次回复未能完成，请重试。",  # 提供消息正文。
            ),  # 结束 self._event 的参数列表。
            self._event("done", status="error"),  # 提供当前状态。
        ]  # 结束当前集合。

    @staticmethod
    async def _resolve_user_query(graph: CompiledStateGraph, config: dict[str, Any], graph_input: Any) -> str:
        if isinstance(graph_input, dict):
            input_messages = graph_input.get("messages") or []
            query = find_latest_user_query(input_messages)
            if query:
                return query
        snapshot = await graph.aget_state(config)
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        return find_latest_user_query(values.get("messages") or [])

    # 先发 run_start，再实时消费图流并与并行合规监护竞速，命中违规立刻中断输出并下发告警卡片。
    async def stream(
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        graph: CompiledStateGraph,  # 传入已编译主图。
        graph_input: Any,  # 接收参数 graph_input，类型由签名约束。
        config: dict[str, Any],  # 传入执行配置。
        context: AgentRuntimeContext | None = None,  # 传入运行上下文。
    ) -> AsyncGenerator[RunEvent, None]:  # 使用固定值明确本项参数。
        """模板主流程：启动事件 -> 逐帧直出 + 并行合规监护 -> 违规中断或收口核验 -> 快照收尾"""
        logger.info(  # 记录关键运行进展。
            "SSE 执行流启动",  # 提供当前调用所需的文本或标识。
            run_id=self.run_id,  # 提供执行尝试 ID。
            thread_id=str(self.thread_id),  # 提供会话 ID。
        )  # 结束参数声明，进入函数体。
        yield self._event("run_start", thread_id=str(self.thread_id))  # 先给客户端当前运行和会话身份，再消费下游事件。

        monitor: StreamingComplianceMonitor | None = None
        if self.review_strategy is not None:
            user_query = await self._resolve_user_query(graph, config, graph_input)
            monitor = StreamingComplianceMonitor(
                review_strategy=self.review_strategy,
                user_query=user_query,
                context=context,
            )
            self._monitor = monitor

        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            raw_stream = graph.astream(
                graph_input,  # 使用graph_input作为当前表达式的输入。
                config=config,  # 提供执行配置。
                context=context,  # 提供运行上下文。
                stream_mode=["tasks", "messages", "updates"],  # 分别取得节点生命周期、Token 与结构化状态更新。
                subgraphs=True,  # 接收子图细粒度的模型和工具事件。
            )
            aborted_for_violation = False
            async with aclosing(raw_stream) as aiter:
                if monitor is None:
                    async for namespace, mode, chunk in aiter:
                        for event in self.handle_chunk(namespace, mode, chunk):
                            yield event
                else:
                    violation_waiter = asyncio.create_task(monitor.violation_event.wait())
                    try:
                        while True:
                            next_chunk_task = asyncio.create_task(anext(aiter))
                            done, _pending = await asyncio.wait(
                                {next_chunk_task, violation_waiter},
                                return_when=asyncio.FIRST_COMPLETED,
                            )
                            if violation_waiter in done:
                                if not next_chunk_task.done():
                                    next_chunk_task.cancel()
                                    with suppress(asyncio.CancelledError, StopAsyncIteration):
                                        await next_chunk_task
                                aborted_for_violation = True
                                break
                            try:
                                namespace, mode, chunk = next_chunk_task.result()
                            except StopAsyncIteration:
                                break
                            for event in self.handle_chunk(namespace, mode, chunk):
                                if monitor.is_violated:
                                    aborted_for_violation = True
                                    break
                                yield event
                            if aborted_for_violation:
                                break
                    finally:
                        if not violation_waiter.done():
                            violation_waiter.cancel()
                            with suppress(asyncio.CancelledError):
                                await violation_waiter

            if monitor is not None and aborted_for_violation and monitor.violation is not None:
                yield await self._persist_compliance_violation(graph, config, monitor.violation)
            elif not self._interrupted:
                if monitor is not None:
                    verdict = await monitor.finalize_check()
                    if monitor.violation is not None:
                        yield await self._persist_compliance_violation(graph, config, monitor.violation)
                    else:
                        await self._persist_turn_approved(
                            graph, config, comment=verdict.comment if verdict else "",
                        )
                else:
                    await self._persist_turn_approved(graph, config)

            for event in await self.finalize(graph, config):  # 逐项处理等待finalize 的结果中的 event。
                yield event  # 向上游逐条交付产生的数据或事件。
        except Exception as exc:  # noqa: BLE001
            for event in self.handle_error(exc):  # 逐项处理handle_error 的结果中的 event。
                yield event  # 向上游逐条交付产生的数据或事件。
        finally:
            if monitor is not None:
                await monitor.aclose()
            self._monitor = None
