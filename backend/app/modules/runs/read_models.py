# 对话历史与诊断 DTO。历史投影在此承接普通消息、工具返回、引用快照及等待人工输入的卡片。

from typing import Any, Literal
from uuid import UUID

from pydantic import BaseModel, Field

from .engine.schemas import InterruptPayload, KnowledgeSource


# 工具调用先以调用 ID 出现，返回消息按同一个 ID 补齐输出和引用。
class ToolCallItem(BaseModel):
    """单次工具调用及执行结果的展示结构"""

    tool_call_id: str
    name: str
    args: dict[str, Any] = Field(default_factory=dict)
    output: str | None = None
    is_error: bool = False
    sources: list[KnowledgeSource] = Field(default_factory=list)


# 短进度文本独立于助手正文，以进度 ID 关联本轮工具事件。
class ProgressItem(BaseModel):
    progress_id: str
    text: str


# 一条客户端可展示记录。工具调用、进度、回答和耗时使用独立字段。
class MessageItem(BaseModel):
    """面向前端渲染的标准化对话消息项（防腐层输出）"""

    id: str
    role: Literal["user", "assistant"]
    content: str = ""
    reasoning: str | None = None
    tool_calls: list[ToolCallItem] = Field(default_factory=list)
    progress: list[ProgressItem] = Field(default_factory=list)
    duration_ms: int | None = None


# 刷新页面时同时提供历史与仍待响应的 HITL，避免页面把已挂起的轮次误当结束。
class ThreadMessagesResponse(BaseModel):
    """会话历史响应：携带消息列表与挂起中的 HITL 中断项"""

    thread_id: UUID
    messages: list[MessageItem] = Field(default_factory=list)
    pending_interrupt: InterruptPayload | None = None


# 检查器按需读取的图快照；next_nodes 和 checkpoint_id 用于辅助定位当前执行位置。
class ThreadStateResponse(BaseModel):
    """当前会话 LangGraph State 快照响应"""

    thread_id: UUID
    next_nodes: list[str] = Field(default_factory=list)
    checkpoint_id: str | None = None
    values: dict[str, Any] = Field(default_factory=dict)
