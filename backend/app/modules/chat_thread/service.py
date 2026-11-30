from uuid import UUID

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, ToolMessage
from langgraph.checkpoint.base import BaseCheckpointSaver
from langgraph.graph.state import CompiledStateGraph
from langgraph.types import StateSnapshot
from sqlalchemy.ext.asyncio import AsyncSession

from app.agents.serialization import (
    extract_message_reasoning,
    extract_message_text,
    extract_pending_interrupt,
    extract_progress_text,
    knowledge_sources,
    is_internal_message,
    serialize_state_values,
)
from app.core.logging import get_logger
from app.agents.turn_timing import turn_duration_ms

from .exceptions import ChatThreadNotFoundError
from .models import ChatThread
from .repository import ChatThreadRepository
from .schemas import (
    ChatThreadItem,
    CreateThreadRequest,
    DeleteThreadRequest,
    MessageItem,
    ProgressItem,
    RenameThreadRequest,
    ThreadMessagesResponse,
    ThreadStateResponse,
    ToolCallItem,
)

logger = get_logger(__name__)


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


class ChatThreadService:
    """会话应用服务：统一对外提供会话归属校验、元数据管理以及 Checkpointer 状态读取"""

    def __init__(
        self,
        session: AsyncSession | None = None,
        graph: CompiledStateGraph | None = None,
        checkpointer: BaseCheckpointSaver | None = None,
        active_threads: set[UUID] | None = None,
    ) -> None:
        self.repo = ChatThreadRepository(session) if session is not None else None
        self.graph = graph
        self.checkpointer = checkpointer
        self.active_threads = active_threads

    def _require_repo(self) -> ChatThreadRepository:
        if self.repo is None:
            raise RuntimeError("ChatThreadService 未注入数据库会话")
        return self.repo

    @staticmethod
    def _to_item(thread: ChatThread) -> ChatThreadItem:
        return ChatThreadItem(
            thread_id=thread.id,
            title=thread.title,
            created_at=thread.created_at,
            updated_at=thread.updated_at,
        )

    def _require_graph(self) -> CompiledStateGraph:
        if self.graph is None:
            raise RuntimeError("ChatThreadService 未注入 graph，无法读取 Checkpointer 状态")
        return self.graph

    async def require_owned(self, user_id: int, thread_id: UUID) -> ChatThread:
        """校验目标会话存在且归属当前用户，否则抛出 404"""
        if self.repo is None:
            thread = await ChatThreadRepository.get_owned_isolated(user_id, thread_id)
        else:
            thread = await self.repo.get_owned(user_id, thread_id)
        if thread is None:
            raise ChatThreadNotFoundError()
        return thread

    async def touch_thread(self, thread: ChatThread) -> None:
        if self.repo is None:
            await ChatThreadRepository.touch_isolated(thread.user_id, thread.id)
        else:
            await self.repo.touch(thread)

    async def apply_auto_title(self, user_id: int, thread_id: UUID, title: str) -> bool:
        """委托仓储在独立短事务中条件写入自动标题"""
        return await ChatThreadRepository.apply_auto_title_isolated(user_id, thread_id, title)

    async def list_threads(self, user_id: int) -> list[ChatThreadItem]:
        threads = await self._require_repo().list_by_user(user_id)
        return [self._to_item(t) for t in threads]

    async def create_thread(self, user_id: int, request: CreateThreadRequest) -> ChatThreadItem:
        """创建新会话：未传 title 时为 default（允许首轮自动命名），显式传了 title 则标记为 user"""
        repo = self._require_repo()
        if request.title is not None:
            thread = await repo.create(user_id, request.title.strip(), title_source="user")
        else:
            thread = await repo.create(user_id, "新会话", title_source="default")
        logger.info(
            "创建新会话",
            user_id=user_id,
            thread_id=str(thread.id),
            title=thread.title,
            title_source=thread.title_source,
        )
        return self._to_item(thread)

    async def rename_thread(self, user_id: int, request: RenameThreadRequest) -> ChatThreadItem:
        thread = await self.require_owned(user_id, request.thread_id)
        updated = await self._require_repo().rename(thread, request.title.strip())
        logger.info(
            "用户重命名会话",
            user_id=user_id,
            thread_id=str(updated.id),
            title=updated.title,
        )
        return self._to_item(updated)

    async def delete_thread(self, user_id: int, request: DeleteThreadRequest) -> None:
        thread = await self.require_owned(user_id, request.thread_id)
        if self.active_threads is not None and thread.id in self.active_threads:
            from app.core.exceptions import ConflictError

            raise ConflictError("该会话正在生成回复中，请先停止后再删除", code="THREAD_BUSY")
        await self._require_repo().delete(thread)
        if self.checkpointer is not None and hasattr(self.checkpointer, "adelete_thread"):
            await self.checkpointer.adelete_thread(str(thread.id))
        logger.info("删除会话及检查点完成", user_id=user_id, thread_id=str(thread.id))

    async def get_messages(self, user_id: int, thread_id: UUID) -> ThreadMessagesResponse:
        await self.require_owned(user_id, thread_id)
        graph = self._require_graph()

        config = {"configurable": {"thread_id": str(thread_id)}}
        snapshot = await graph.aget_state(config)
        pending_interrupt = extract_pending_interrupt(snapshot)
        if pending_interrupt is not None:
            snapshot = await graph.aget_state(config, subgraphs=True)
            pending_interrupt = extract_pending_interrupt(snapshot)
        values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
        raw_messages = _checkpoint_messages(snapshot) if pending_interrupt else values.get("messages") or []
        return ThreadMessagesResponse(
            thread_id=thread_id,
            messages=_messages_to_items(raw_messages),
            pending_interrupt=pending_interrupt,
        )

    async def get_state(self, user_id: int, thread_id: UUID) -> ThreadStateResponse:
        await self.require_owned(user_id, thread_id)
        graph = self._require_graph()

        snapshot = await graph.aget_state({"configurable": {"thread_id": str(thread_id)}})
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
