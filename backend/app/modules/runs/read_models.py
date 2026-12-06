# 对话历史与诊断 DTO。历史投影在此承接普通消息、工具返回、引用快照、合规拦截卡片及等待人工输入的卡片。

from typing import Any, Literal  # 引入供本文件共用的 Any、Literal。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from pydantic import BaseModel, Field  # 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。

from .engine.schemas import InterruptPayload, KnowledgeSource  # 引入供本文件共用的 InterruptPayload、KnowledgeSource。


# 工具调用先以调用 ID 出现，返回消息按同一个 ID 补齐输出和引用。
class ToolCallItem(BaseModel):  # 工具调用先以调用 ID 出现，返回消息按同一个 ID 补齐输出和引用。
    """单次工具调用及执行结果的展示结构"""

    tool_call_id: str  # 声明tool_call_id的类型约束。
    name: str  # 声明name的类型约束。
    args: dict[str, Any] = Field(default_factory=dict)  # 为调用参数声明字段约束、默认值或环境别名。
    output: str | None = None  # 设置output并声明其类型。
    is_error: bool = False  # 设置is_error并声明其类型。
    sources: list[KnowledgeSource] = Field(default_factory=list)  # 为命中片段的来源快照声明字段约束、默认值或环境别名。


# 短进度文本独立于助手正文，以进度 ID 关联本轮工具事件。
class ProgressItem(BaseModel):  # 短进度文本独立于助手正文，以进度 ID 关联本轮工具事件。
    progress_id: str  # 声明progress_id的类型约束。
    text: str  # 声明text的类型约束。


class ComplianceViolationItem(BaseModel):
    """并行合规审核触发违规拦截后展示在前端的规则告警卡片载荷。"""

    violated_rules: list[str] = Field(default_factory=list)
    reason: str = ""
    notice: str


# 一条客户端可展示记录。工具调用、进度、回答、合规告警和耗时使用独立字段。
class MessageItem(BaseModel):  # 一条客户端可展示记录。工具调用、进度、回答、合规告警和耗时使用独立字段。
    """面向前端渲染的标准化对话消息项（防腐层输出）"""

    id: str  # 声明id的类型约束。
    role: Literal["user", "assistant"]  # 声明模型职责的类型约束。
    content: str = ""  # 设置正文内容并声明其类型。
    reasoning: str | None = None  # 设置reasoning并声明其类型。
    tool_calls: list[ToolCallItem] = Field(default_factory=list)  # 为tool_calls声明字段约束、默认值或环境别名。
    progress: list[ProgressItem] = Field(default_factory=list)  # 为progress声明字段约束、默认值或环境别名。
    compliance_violation: ComplianceViolationItem | None = None  # 合规拦截卡片载荷（存在时隐藏原正文）。
    duration_ms: int | None = None  # 设置duration_ms并声明其类型。


# 刷新页面时同时提供历史与仍待响应的 HITL，避免页面把已挂起的轮次误当结束。
class ThreadMessagesResponse(BaseModel):  # 刷新页面时同时提供历史与仍待响应的 HITL，避免页面把已挂起的轮次误当结束。
    """会话历史响应：携带消息列表与挂起中的 HITL 中断项"""

    thread_id: UUID  # 声明会话 ID的类型约束。
    messages: list[MessageItem] = Field(default_factory=list)  # 为消息序列声明字段约束、默认值或环境别名。
    pending_interrupt: InterruptPayload | None = None  # 设置pending_interrupt并声明其类型。


# 检查器按需读取的图快照；next_nodes 和 checkpoint_id 用于辅助定位当前执行位置。
class ThreadStateResponse(BaseModel):  # 检查器按需读取的图快照；next_nodes 和 checkpoint_id 用于辅助定位当前执行位置。
    """当前会话 LangGraph State 快照响应"""

    thread_id: UUID  # 声明会话 ID的类型约束。
    next_nodes: list[str] = Field(default_factory=list)  # 为next_nodes声明字段约束、默认值或环境别名。
    checkpoint_id: str | None = None  # 设置checkpoint_id并声明其类型。
    values: dict[str, Any] = Field(default_factory=dict)  # 为values声明字段约束、默认值或环境别名。
