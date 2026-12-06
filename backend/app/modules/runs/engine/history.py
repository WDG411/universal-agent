# 将已有检查点投影成会话历史和调试快照。刷新时从同一会话键恢复正文、进度、工具结果、合规告警卡片与 HITL。

from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, ToolMessage  # 识别或构造模型消息，并识别或构造用户消息。
from langgraph.types import StateSnapshot  # 引入 StateSnapshot，供下文使用。

# 引入供本文件共用的 ComplianceViolationItem、MessageItem、ProgressItem、ThreadMessagesResponse、ThreadStateResponse。
from ..read_models import (
    ComplianceViolationItem,
    MessageItem,
    ProgressItem,
    ThreadMessagesResponse,
    ThreadStateResponse,
    ToolCallItem,
)
from .execution import RunExecution, checkpoint_config  # 包装主图执行和流式翻译能力。
from .serialization import (  # 从 .serialization 引入下面这组依赖。
    extract_message_reasoning,  # 补全当前多行表达式的组成项。
    extract_message_text,  # 补全当前多行表达式的组成项。
    extract_pending_interrupt,  # 补全当前多行表达式的组成项。
    extract_progress_text,  # 补全当前多行表达式的组成项。
    knowledge_sources,  # 补全当前多行表达式的组成项。
    is_internal_message,  # 补全当前多行表达式的组成项。
    serialize_state_values,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from .turn_timing import latest_assistant_reply, turn_duration_ms


# 图被打断时，最新工具消息可能仍留在子图。递归读取并用消息 ID 合并，保持唯一且可回看。
def _checkpoint_messages(snapshot: StateSnapshot) -> list[BaseMessage]:  # 图被打断时，最新工具消息可能仍留在子图。递归读取并用消息 ID 合并，保持唯一且可回看。
    """合并挂起子图的消息，使刷新后仍能看到尚未回写到主图的工具调用。"""
    messages = {}  # 设置消息序列。
    for message in snapshot.values.get("messages", []):  # 逐项处理查找指定键并允许按默认值处理缺失中的 消息正文。
        messages[message.id or id(message)] = message  # 设置messages[message.id or id(message)]。
    for task in snapshot.tasks:  # 逐项处理snapshot的 tasks中的 task。
        if isinstance(task.state, StateSnapshot):  # 仅当条件成立时执行：isinstance 的结果。
            for message in _checkpoint_messages(task.state):  # 逐项处理_checkpoint_messages 的结果中的 消息正文。
                messages[message.id or id(message)] = message  # 设置messages[message.id or id(message)]。
    return list(messages.values())  # 返回展开为列表。


def _extract_compliance_violation(msg: AIMessage) -> ComplianceViolationItem | None:
    raw = (getattr(msg, "additional_kwargs", None) or {}).get("compliance_violation")
    if not isinstance(raw, dict):
        return None
    try:
        return ComplianceViolationItem.model_validate(raw)
    except Exception:  # noqa: BLE001
        return None


# 过滤内部消息，按工具调用 ID 回填工具输出与引用。进度工具使用专门字段呈现。
def _messages_to_items(raw_messages: list[BaseMessage]) -> list[MessageItem]:  # 过滤内部消息，按工具调用 ID 回填工具输出与引用。进度工具使用专门字段呈现。
    """将 LangGraph 原始消息序列折叠为前端展示用的 MessageItem 列表（过滤内部审核消息）"""
    items: list[MessageItem] = []  # 设置items并声明其类型。
    tool_index: dict[str, ToolCallItem] = {}  # 设置tool_index并声明其类型。

    for idx, msg in enumerate(raw_messages):  # 逐项处理enumerate 的结果中的 有序元组。
        if is_internal_message(msg):  # 仅当条件成立时执行：is_internal_message 的结果。
            continue  # 结束当前项的处理并检查下一项。

        msg_id = str(getattr(msg, "id", None) or f"msg_{idx}")  # 转换为字符串，结果存入msg_id。
        if isinstance(msg, HumanMessage):  # 仅当条件成立时执行：isinstance 的结果。
            items.append(  # 把当前项追加到末尾。
                MessageItem(  # 使用MessageItem作为当前表达式的输入。
                    id=msg_id,  # 为调用传入 id。
                    role="user",  # 提供模型职责。
                    content=extract_message_text(msg.content),  # 提供正文内容。
                    duration_ms=turn_duration_ms(msg),  # 为调用传入 duration_ms。
                )  # 结束 MessageItem 的参数列表。
            )  # 结束参数声明，进入函数体。
        elif isinstance(msg, AIMessage):  # 仅当条件成立时执行：isinstance 的结果。
            violation = _extract_compliance_violation(msg)
            reasoning = None if violation else extract_message_reasoning(msg)
            tool_calls: list[ToolCallItem] = []  # 设置tool_calls并声明其类型。
            progress: list[ProgressItem] = []  # 设置progress并声明其类型。
            for tc in getattr(msg, "tool_calls", None) or []:  # 逐项处理getattr 的结果或有序列表中的 tc。
                if tc.get("name") == "report_progress":  # 仅当条件成立时执行：查找指定键并允许按默认值处理缺失等于「report_progress」。
                    text = extract_progress_text(tc.get("args"))  # extract_progress_text 的结果，结果存入text。
                    if text and tc.get("id"):  # 仅当条件成立时执行：text且查找指定键并允许按默认值处理缺失。
                        progress.append(ProgressItem(progress_id=tc["id"], text=text))  # 把当前项追加到末尾。
                    continue  # 结束当前项的处理并检查下一项。
                tc_item = ToolCallItem(  # 创建 ToolCallItem 实例，结果存入tc_item。
                    tool_call_id=str(tc.get("id", "")),  # 为调用传入 tool_call_id。
                    name=str(tc.get("name", "")),  # 为调用传入 name。
                    args=tc.get("args") if isinstance(tc.get("args"), dict) else {},  # 提供调用参数。
                )  # 结束 ToolCallItem 的参数列表。
                tool_calls.append(tc_item)  # 把当前项追加到末尾。
                if tc_item.tool_call_id:  # 仅当条件成立时执行：tc_item的 tool_call_id。
                    tool_index[tc_item.tool_call_id] = tc_item  # 设置tool_index[tc_item.tool_call_id]。

            items.append(  # 把当前项追加到末尾。
                MessageItem(  # 使用MessageItem作为当前表达式的输入。
                    id=msg_id,  # 为调用传入 id。
                    role="assistant",  # 提供模型职责。
                    content="" if (msg.tool_calls or violation) else extract_message_text(msg.content),  # 提供正文内容。
                    reasoning=reasoning,  # 为调用传入 reasoning。
                    tool_calls=tool_calls,  # 为调用传入 tool_calls。
                    progress=progress,  # 为调用传入 progress。
                    compliance_violation=violation,
                )  # 结束 MessageItem 的参数列表。
            )  # 结束参数声明，进入函数体。
        elif isinstance(msg, ToolMessage):  # 仅当条件成立时执行：isinstance 的结果。
            tc_id = str(getattr(msg, "tool_call_id", ""))  # 转换为字符串，结果存入tc_id。
            if tc_id in tool_index:  # 仅当条件成立时执行：tc_id属于tool_index。
                tool_index[tc_id].sources = knowledge_sources(msg)  # knowledge_sources 的结果，结果存入tool_index[tc_id].sources。
                tool_index[tc_id].output = extract_message_text(msg.content)  # 规范化消息的可见文本，结果存入tool_index[tc_id].output。
                tool_index[tc_id].is_error = getattr(msg, "status", None) == "error"  # 设置tool_index[tc_id].is_error。

    return items  # 返回items。


class CheckpointHistory:  # 定义 CheckpointHistory 的数据结构与行为。
    def __init__(self, execution: RunExecution) -> None:  # 初始化实例持有的依赖与内部状态。
        self.execution = execution  # 设置self.execution。

    async def get_completed_reply(self, thread_id: UUID, message_id: str) -> str | None:
        snapshot = await self.execution.graph.aget_state(checkpoint_config(thread_id))
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        messages: list[BaseMessage] = values.get("messages") or []
        turn_end = len(messages)
        for index in range(turn_end - 1, -1, -1):
            message = messages[index]
            if not isinstance(message, HumanMessage) or is_internal_message(message):
                continue
            if turn_duration_ms(message) is not None:
                answer = latest_assistant_reply(messages[index + 1:turn_end])
                if answer is not None and answer.id == message_id:
                    return extract_message_text(answer.content).strip() or None
            turn_end = index
        return None

    # 存在挂起项才额外读取子图快照。正常完成时直接使用主图折叠后的历史。
    async def get_messages(self, thread_id: UUID) -> ThreadMessagesResponse:  # 存在挂起项才额外读取子图快照。正常完成时直接使用主图折叠后的历史。
        config = checkpoint_config(thread_id)  # checkpoint_config 的结果，结果存入执行配置。
        snapshot = await self.execution.graph.aget_state(config)  # 等待aget_state 的结果，结果存入snapshot。
        pending_interrupt = extract_pending_interrupt(snapshot)  # 从持久状态中提取未决的人机交互，结果存入pending_interrupt。
        if pending_interrupt is not None:  # 仅当条件成立时执行：pending_interrupt不指向空值。
            snapshot = await self.execution.graph.aget_state(config, subgraphs=True)  # 等待aget_state 的结果，结果存入snapshot。
            pending_interrupt = extract_pending_interrupt(snapshot)  # 从持久状态中提取未决的人机交互，结果存入pending_interrupt。
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}  # 按当前条件为values选择对应值。
        raw_messages = _checkpoint_messages(snapshot) if pending_interrupt else values.get("messages") or []  # 按当前条件为raw_messages选择对应值。
        return ThreadMessagesResponse(  # 返回创建 ThreadMessagesResponse 实例。
            thread_id=thread_id,  # 提供会话 ID。
            messages=_messages_to_items(raw_messages),  # 提供消息序列。
            pending_interrupt=pending_interrupt,  # 为调用传入 pending_interrupt。
        )  # 结束 ThreadMessagesResponse 的参数列表。

    # 为调试器提取当前 Checkpoint ID、后续节点以及 JSON 兼容的字段。
    async def get_state(self, thread_id: UUID) -> ThreadStateResponse:  # 为调试器提取当前 Checkpoint ID、后续节点以及 JSON 兼容的字段。
        snapshot = await self.execution.graph.aget_state(checkpoint_config(thread_id))  # 等待aget_state 的结果，结果存入snapshot。
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}  # 按当前条件为values选择对应值。
        next_nodes = list(snapshot.next) if snapshot and snapshot.next else []  # 按当前条件为next_nodes选择对应值。
        checkpoint_id = None  # 设置checkpoint_id。
        if snapshot and snapshot.config:  # 仅当条件成立时执行：snapshot且执行配置。
            checkpoint_id = snapshot.config.get("configurable", {}).get("checkpoint_id")  # 查找指定键并允许按默认值处理缺失，结果存入checkpoint_id。

        return ThreadStateResponse(  # 返回创建 ThreadStateResponse 实例。
            thread_id=thread_id,  # 提供会话 ID。
            next_nodes=next_nodes,  # 为调用传入 next_nodes。
            checkpoint_id=checkpoint_id,  # 为调用传入 checkpoint_id。
            values=serialize_state_values(values),  # 为调用传入 values。
        )  # 结束 ThreadStateResponse 的参数列表。
