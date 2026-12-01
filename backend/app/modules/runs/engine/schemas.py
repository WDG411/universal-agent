# 统一表示来源证据、路由与审核决定，以及 HITL 交互载荷。这些类型支撑图逻辑与协议投影。

from typing import Any, Literal

from pydantic import BaseModel, Field

InterruptKind = Literal["approval", "edit", "input"]
DecisionAction = Literal["approve", "reject", "edit", "input"]
WorkflowId = Literal["task_agent", "knowledge_agent", "chitchat", "fallback"]


class KnowledgeSource(BaseModel):
    """一次召回时的来源快照，可独立于原始索引回放。"""

    parent_id: str
    kb_id: str
    doc_id: str
    file_name: str
    section_path: list[str]
    content: str

    # 引用 ID 与来源快照内容一起交给模型，前端据同一 ID 找到对应摘录。
    def model_context(self) -> str:
        section = " > ".join(self.section_path) or "正文"
        return f"文件：{self.file_name}\n章节：{section}\n[来源](#source-{self.parent_id})\n{self.content}"


class RouteDecision(BaseModel):
    """RouteNode 意图识别结构化结果"""

    workflow: WorkflowId = Field(
        description=(
            "目标子工作流："
            "task_agent（任务执行、技术问答、复杂规划、工具与计算）；"
            "knowledge_agent（知识库、条款、规范文档检索问答）；"
            "chitchat（日常寒暄闲聊）；"
            "fallback（输入过短且完全无法判断意图，需引导补充信息）"
        )
    )
    reason: str = Field(description="选择该子工作流的简要理由")


class ReviewDecision(BaseModel):
    """ReviewNode 输出审核结构化结果"""

    passed: bool = Field(description="候选回复是否准确、完整回应了用户核心诉求且无明显幻觉或遗漏")
    comment: str = Field(description="审核评估摘要")
    revision_instruction: str = Field(
        default="",
        description="当 passed=False 时，给子工作流的具体修正要求；passed=True 时留空",
    )


class ThreadTitleResult(BaseModel):
    """会话首轮意图识别与标题生成结构化输出"""

    intent: str = Field(description="用户核心意图简述")
    title: str = Field(description="简短中文会话标题（4~14字，不带标点）")


class InterruptPayload(BaseModel):
    """HITL 中断载荷领域模型（与 docs/protocol.md 对齐）"""

    interrupt_id: str
    kind: InterruptKind = "approval"
    title: str
    description: str | None = None
    payload: dict[str, Any] = Field(default_factory=dict)


class ResumeDecision(BaseModel):
    """HITL 人工决策领域模型：经 /api/chat/resume 传入 Command(resume=...)"""

    action: DecisionAction
    data: dict[str, Any] = Field(default_factory=dict)
    reason: str | None = None
