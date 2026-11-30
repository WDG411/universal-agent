from datetime import datetime
from typing import Annotated, Any, Literal
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field, StringConstraints

from app.agents.schemas import InterruptPayload, KnowledgeSource

TrimmedTitle = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=200)]


class CreateThreadRequest(BaseModel):
    """新建会话请求体"""

    title: TrimmedTitle | None = None


class RenameThreadRequest(BaseModel):
    """重命名会话请求体"""

    thread_id: UUID
    title: TrimmedTitle


class DeleteThreadRequest(BaseModel):
    """删除会话请求体"""

    thread_id: UUID


class ChatThreadItem(BaseModel):
    """会话列表单项视图"""

    model_config = ConfigDict(from_attributes=True)

    thread_id: UUID
    title: str
    created_at: datetime
    updated_at: datetime


class ToolCallItem(BaseModel):
    """单次工具调用及执行结果的展示结构"""

    tool_call_id: str
    name: str
    args: dict[str, Any] = Field(default_factory=dict)
    output: str | None = None
    is_error: bool = False
    sources: list[KnowledgeSource] = Field(default_factory=list)


class ProgressItem(BaseModel):
    progress_id: str
    text: str


class MessageItem(BaseModel):
    """面向前端渲染的标准化对话消息项（防腐层输出）"""

    id: str
    role: Literal["user", "assistant"]
    content: str = ""
    reasoning: str | None = None
    tool_calls: list[ToolCallItem] = Field(default_factory=list)
    progress: list[ProgressItem] = Field(default_factory=list)
    duration_ms: int | None = None


class ThreadMessagesResponse(BaseModel):
    """会话历史响应：携带消息列表与挂起中的 HITL 中断项"""

    thread_id: UUID
    messages: list[MessageItem] = Field(default_factory=list)
    pending_interrupt: InterruptPayload | None = None


class ThreadStateResponse(BaseModel):
    """当前会话 LangGraph State 快照响应"""

    thread_id: UUID
    next_nodes: list[str] = Field(default_factory=list)
    checkpoint_id: str | None = None
    values: dict[str, Any] = Field(default_factory=dict)
