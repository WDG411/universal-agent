from uuid import UUID

from pydantic import BaseModel, Field

from app.agents.schemas import ResumeDecision


class ChatStreamRequest(BaseModel):
    """发起新对话请求体（POST /api/chat/stream）：要求显式传入 agent_id"""

    thread_id: UUID
    message: str = Field(min_length=1, max_length=16000)
    agent_id: str = Field(min_length=1)
    kb_ids: list[UUID] = Field(default_factory=list)


class ChatResumeRequest(BaseModel):
    """恢复 HITL 挂起执行请求体（POST /api/chat/resume）：要求显式传入 agent_id"""

    thread_id: UUID
    interrupt_id: str = Field(min_length=1)
    decision: ResumeDecision
    agent_id: str = Field(min_length=1)
    kb_ids: list[UUID] = Field(default_factory=list)
