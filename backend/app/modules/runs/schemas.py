# 定义开场和 HITL 恢复请求。新轮次接收模型覆盖；恢复使用原轮次持久化的上下文。

from uuid import UUID

from pydantic import BaseModel, Field, PrivateAttr

from app.modules.runs.engine.schemas import ResumeDecision
from app.infra.llm.roles import ModelSelections


class ChatStreamRequest(BaseModel):
    """发起新对话请求体（POST /api/chat/stream）：要求显式传入 agent_id"""

    thread_id: UUID
    message: str = Field(min_length=1, max_length=16000)
    agent_id: str = Field(min_length=1)
    kb_ids: list[UUID] = Field(default_factory=list)
    models: ModelSelections = Field(default_factory=dict)


# 模型覆盖保存在服务端私有属性中。反序列化客户端请求时只接收恢复所需的公开字段。
class ChatResumeRequest(BaseModel):
    """恢复 HITL 挂起执行请求体（POST /api/chat/resume）：要求显式传入 agent_id"""

    thread_id: UUID
    interrupt_id: str = Field(min_length=1)
    decision: ResumeDecision
    agent_id: str = Field(min_length=1)
    kb_ids: list[UUID] = Field(default_factory=list)
    _models: ModelSelections = PrivateAttr(default_factory=dict)

    @property
    def models(self) -> ModelSelections:
        return self._models
