# 定义开场和 HITL 恢复请求。新轮次接收模型覆盖；恢复使用原轮次持久化的上下文。

from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from pydantic import BaseModel, Field, PrivateAttr  # 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。

from app.modules.runs.engine.schemas import ResumeDecision  # 引入 ResumeDecision，供下文使用。
from app.modules.runs.engine.state import RunContextSnapshot, WorkflowModelDefaults
from app.infra.llm.roles import ModelSelections  # 引入 ModelSelections，供下文使用。


class ChatStreamRequest(BaseModel):  # 定义 ChatStreamRequest 的数据结构与行为。
    """发起新对话请求体（POST /api/chat/stream）"""

    thread_id: UUID  # 声明会话 ID的类型约束。
    # 正文长度在流开始前验证，超过限制不会写用户消息或创建执行尝试。
    message: str = Field(min_length=1, max_length=16000)  # 为消息正文声明字段约束、默认值或环境别名。
    kb_ids: list[UUID] = Field(default_factory=list)  # 为知识库 ID 列表声明字段约束、默认值或环境别名。
    # 每次发送可按职责覆盖模型。未覆盖的职责交给服务端默认绑定。
    models: ModelSelections = Field(default_factory=dict)  # 为models声明字段约束、默认值或环境别名。
    voice_mode: bool = False  # 语音对话模式：启用独立低延迟 voice_graph（零路由、口语短句、非阻塞收口）。


# 模型覆盖保存在服务端私有属性中。反序列化客户端请求时只接收恢复所需的公开字段。
class ChatResumeRequest(BaseModel):  # 模型覆盖保存在服务端私有属性中。反序列化客户端请求时只接收恢复所需的公开字段。
    """恢复 HITL 挂起执行请求体（POST /api/chat/resume）"""

    thread_id: UUID  # 声明会话 ID的类型约束。
    # 使用具体中断 ID，服务层会将它与持久化的未决卡片核对。
    interrupt_id: str = Field(min_length=1)  # 为待恢复中断 ID声明字段约束、默认值或环境别名。
    # 人工选择是恢复请求唯一的执行输入，模型与挂载另从检查点读取。
    decision: ResumeDecision  # 声明结构化决定的类型约束。
    _run_context: RunContextSnapshot | None = PrivateAttr(default=None)

    @property  # 由 property 为下方定义注册运行行为。
    def kb_ids(self) -> list[UUID]:  # 声明 kb_ids 入口，具体输入和返回值由签名约束。
        return [UUID(kb_id) for kb_id in self._run_context["kb_ids"]] if self._run_context else []

    @property  # 由 property 为下方定义注册运行行为。
    def models(self) -> ModelSelections:  # 声明 models 入口，具体输入和返回值由签名约束。
        return self._run_context.get("models", {}) if self._run_context else {}

    @property
    def default_models(self) -> WorkflowModelDefaults | None:
        return self._run_context.get("default_models") if self._run_context else None
