# 将已有检查点投影成会话历史和调试快照。刷新时从同一会话键恢复正文、进度、工具结果与 HITL。

from uuid import UUID

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, ToolMessage
from langgraph.types import StateSnapshot

from ..read_models import MessageItem, ProgressItem, ThreadMessagesResponse, ThreadStateResponse, ToolCallItem
from .execution import RunExecution, checkpoint_config
from .serialization import (
    extract_message_reasoning,
    extract_message_text,
    extract_pending_interrupt,
    extract_progress_text,
    knowledge_sources,
    is_internal_message,
    serialize_state_values,
)
from .turn_timing import turn_duration_ms


# 图被打断时，最新工具消息可能仍留在子图。递归读取并用消息 ID 合并，保持唯一且可回看。
def _checkpoint_messages(snapshot: StateSnapshot) -> list[BaseMessage]:
    """合并挂起子图的消息，使刷新后仍能看到尚未回写到主图的工具调用。"""
    messages = {}
    for message in snapshot.values.get("messages", []):
        messages[message.id or id(message)] = message
    for task in snapshot.tasks:
        if isinstance(task.state, StateSnapshot):
            for message in _checkpoint_messages(task.state):
                messages[message.id or id(message)] = message
    return list(messages.values())


# 过滤内部消息，按工具调用 ID 回填工具输出与引用。进度工具使用专门字段呈现。
def _messages_to_items(raw_messages: list[BaseMessage]) -> list[MessageItem]:
    """将 LangGraph 原始消息序列折叠为前端展示用的 MessageItem 列表（过滤内部审核消息）"""
    items: list[MessageItem] = []
    tool_index: dict[str, ToolCallItem] = {}

    for idx, msg in enumerate(raw_messages):
        if is_internal_message(msg):
            continue

        msg_id = str(getattr(msg, "id", None) or f"msg_{idx}")
        if isinstance(msg, HumanMessage):
            items.append(
                MessageItem(
                    id=msg_id,
                    role="user",
                    content=extract_message_text(msg.content),
                    duration_ms=turn_duration_ms(msg),
                )
            )
        elif isinstance(msg, AIMessage):
            reasoning = extract_message_reasoning(msg)
            tool_calls: list[ToolCallItem] = []
            progress: list[ProgressItem] = []
            for tc in getattr(msg, "tool_calls", None) or []:
                if tc.get("name") == "report_progress":
                    text = extract_progress_text(tc.get("args"))
                    if text and tc.get("id"):
                        progress.append(ProgressItem(progress_id=tc["id"], text=text))
                    continue
                tc_item = ToolCallItem(
                    tool_call_id=str(tc.get("id", "")),
                    name=str(tc.get("name", "")),
                    args=tc.get("args") if isinstance(tc.get("args"), dict) else {},
                )
                tool_calls.append(tc_item)
                if tc_item.tool_call_id:
                    tool_index[tc_item.tool_call_id] = tc_item

            items.append(
                MessageItem(
                    id=msg_id,
                    role="assistant",
                    content="" if msg.tool_calls else extract_message_text(msg.content),
                    reasoning=reasoning,
                    tool_calls=tool_calls,
                    progress=progress,
                )
            )
        elif isinstance(msg, ToolMessage):
            tc_id = str(getattr(msg, "tool_call_id", ""))
            if tc_id in tool_index:
                tool_index[tc_id].sources = knowledge_sources(msg)
                tool_index[tc_id].output = extract_message_text(msg.content)
                tool_index[tc_id].is_error = getattr(msg, "status", None) == "error"

    return items


class CheckpointHistory:
    def __init__(self, execution: RunExecution) -> None:
        self.execution = execution

    # 存在挂起项才额外读取子图快照。正常完成时直接使用主图折叠后的历史。
    async def get_messages(self, thread_id: UUID) -> ThreadMessagesResponse:
        config = checkpoint_config(thread_id)
        snapshot = await self.execution.graph.aget_state(config)
        pending_interrupt = extract_pending_interrupt(snapshot)
        if pending_interrupt is not None:
            snapshot = await self.execution.graph.aget_state(config, subgraphs=True)
            pending_interrupt = extract_pending_interrupt(snapshot)
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        raw_messages = _checkpoint_messages(snapshot) if pending_interrupt else values.get("messages") or []
        return ThreadMessagesResponse(
            thread_id=thread_id,
            messages=_messages_to_items(raw_messages),
            pending_interrupt=pending_interrupt,
        )

    # 为调试器提取当前 Checkpoint ID、后续节点以及 JSON 兼容的字段。
    async def get_state(self, thread_id: UUID) -> ThreadStateResponse:
        snapshot = await self.execution.graph.aget_state(checkpoint_config(thread_id))
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        next_nodes = list(snapshot.next) if snapshot and snapshot.next else []
        checkpoint_id = None
        if snapshot and snapshot.config:
            checkpoint_id = snapshot.config.get("configurable", {}).get("checkpoint_id")

        return ThreadStateResponse(
            thread_id=thread_id,
            next_nodes=next_nodes,
            checkpoint_id=checkpoint_id,
            values=serialize_state_values(values),
        )
