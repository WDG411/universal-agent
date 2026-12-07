# 统一表示来源证据、路由与审核决定，以及 HITL 交互载荷。这些类型支撑图逻辑与协议投影。

from typing import Any, Literal  # 引入供本文件共用的 Any、Literal。

from pydantic import BaseModel, Field  # 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。

InterruptKind = Literal["approval", "edit", "input"]  # 设置InterruptKind。
DecisionAction = Literal["approve", "reject", "edit", "input"]  # 设置DecisionAction。
ResponseBranch = Literal["chitchat", "normal"]  # 设置ResponseBranch。


class KnowledgeSource(BaseModel):  # 定义 KnowledgeSource 的数据结构与行为。
    """一次召回时的来源快照，可独立于原始索引回放。"""

    parent_id: str  # 声明父块 ID的类型约束。
    kb_id: str  # 声明知识库 ID的类型约束。
    doc_id: str  # 声明文档 ID的类型约束。
    file_name: str  # 声明用户原始文件名的类型约束。
    section_path: list[str]  # 声明章节层级的类型约束。
    content: str  # 声明正文内容的类型约束。

    # 引用 ID 与来源快照内容一起交给模型，前端据同一 ID 找到对应摘录。
    def model_context(self) -> str:  # 引用 ID 与来源快照内容一起交给模型，前端据同一 ID 找到对应摘录。
        section = " > ".join(self.section_path) or "正文"  # 设置section。
        return f"文件：{self.file_name}\n章节：{section}\n[来源](#source-{self.parent_id})\n{self.content}"  # 返回带运行值的文本。


class RouteDecision(BaseModel):  # 定义 RouteDecision 的数据结构与行为。
    """同一次意图识别返回分支、简要理由和可选标题。"""

    branch: ResponseBranch = Field(description="闲聊选 chitchat，具体请求或待澄清输入选 normal")  # 为branch声明字段约束、默认值或环境别名。
    reason: str = Field(description="选择该回复分支的简要理由")  # 为reason声明字段约束、默认值或环境别名。
    title: str | None = Field(default=None, description="首次需要标题时生成简短主题，其余轮次留空")  # 为展示标题声明字段约束、默认值或环境别名。


class ReviewDecision(BaseModel):  # 定义 ReviewDecision 的数据结构与行为。
    """ReviewNode 合规审核结构化结果"""

    passed: bool = Field(description="本轮用户输入与候选回复是否均符合所有规则说明与使用条款；均未违规为 True，任一方违规为 False")  # 为passed声明字段约束、默认值或环境别名。
    comment: str = Field(description="合规审核结论摘要")  # 为comment声明字段约束、默认值或环境别名。
    violated_rules: list[str] = Field(  # 为violated_rules声明字段约束、默认值或环境别名。
        default_factory=list,  # 提供字段的默认值。
        description="当 passed=False 时列出触发的规则名称或条款条目；passed=True 时为空列表",  # 提供可读约束说明。
    )  # 结束 Field 的参数列表。
    replacement_reply: str = Field(  # 为replacement_reply声明字段约束、默认值或环境别名。
        default="",  # 提供字段的默认值。
        description="当 passed=False 时，用于替代原回复的合规答复或拦截说明；passed=True 时留空",  # 提供可读约束说明。
    )  # 结束 Field 的参数列表。


class InterruptPayload(BaseModel):  # 定义 InterruptPayload 的数据结构与行为。
    """HITL 中断载荷领域模型（与 docs/protocol.md 对齐）"""

    interrupt_id: str  # 声明待恢复中断 ID的类型约束。
    kind: InterruptKind = "approval"  # 设置类型标识并声明其类型。
    title: str  # 声明展示标题的类型约束。
    description: str | None = None  # 设置可读约束说明并声明其类型。
    payload: dict[str, Any] = Field(default_factory=dict)  # 为结构化载荷声明字段约束、默认值或环境别名。


class ResumeDecision(BaseModel):  # 定义 ResumeDecision 的数据结构与行为。
    """HITL 人工决策领域模型：经 /api/chat/resume 传入 Command(resume=...)"""

    action: DecisionAction  # 声明action的类型约束。
    data: dict[str, Any] = Field(default_factory=dict)  # 为data声明字段约束、默认值或环境别名。
    reason: str | None = None  # 设置reason并声明其类型。
