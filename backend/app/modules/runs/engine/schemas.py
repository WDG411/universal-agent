# 统一表示来源证据、路由与审核决定，以及 HITL 交互载荷。这些类型支撑图逻辑与协议投影。

from typing import Any, Literal

from pydantic import BaseModel, Field

InterruptKind = Literal["approval", "edit", "input"]
DecisionAction = Literal["approve", "reject", "edit", "input"]
ResponseBranch = Literal["chitchat", "normal"]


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
    """同一次意图识别返回分支、简要理由和可选标题。"""

    branch: ResponseBranch = Field(description="闲聊选 chitchat，具体请求或待澄清输入选 normal")
    reason: str = Field(description="选择该分支的简短理由")
    title: str | None = Field(default=None, description="需要标题时生成简短主题，否则留空")


class ReviewDecision(BaseModel):
    """合规审核结构化裁决结果。"""

    passed: bool = Field(description="本轮用户输入与助手回复是否均符合规则")
    comment: str = Field(description="简短裁决理由（违规时指明触发方与事实）")
    violated_rules: list[str] = Field(
        default_factory=list,
        description="违规时列出触发的规则条目，通过时为空列表",
    )
    replacement_reply: str = Field(
        default="",
        description="违规时面向用户的简短拦截提示，通过时留空",
    )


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
