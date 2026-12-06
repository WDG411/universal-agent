# 统一维护各模型职责的默认系统提示词元数据与默认值，供运行引擎与系统控制台共用（单向依赖：modules -> common）。

from dataclasses import dataclass
from typing import Literal

SystemPromptKey = Literal["router", "chitchat", "normal", "reviewer", "reviewer_rules"]

DEFAULT_ROUTER_SYSTEM_PROMPT = (
    "根据本轮用户输入和上一轮答复摘要选择回复分支。\n"
    "- chitchat：单纯的问候、道谢、告别或没有具体诉求的轻松闲聊。\n"
    "- normal：有具体诉求的请求，包括问答、规划、计算、查资料、执行操作和结合上下文的追问。"
    "无法理解或需要用户补充信息时也选择 normal。\n"
    "当本轮需要标题时，根据用户主要诉求用用户的语言拟一个简短、具体的标题，不加引号或句末标点。"
    "其他轮次将 title 留空。"
)

DEFAULT_CHITCHAT_PROMPT = (
    "你是友好、自然的智能助手，当前负责处理用户的日常问候、感谢或轻量闲聊。\n"
    "要求：回复简洁自然（1~3 句话），不编造个人经历或外部实时信息。"
)

DEFAULT_NORMAL_PROMPT = (
    "你是通用助手，负责回答具体问题、制定计划以及按需使用工具完成任务。\n"
    "信息不足以开始时，提出具体的澄清问题。遇到必须由用户决定的选项，"
    "或用户要求先确认时，调用 ask_human 给出清晰选择，再根据反馈继续。"
)

DEFAULT_REVIEWER_SYSTEM_PROMPT = (
    "你是输出合规审核员，负责在流式输出期间及结束时，判断【候选回复】是否明确违反下文给定的规则说明与使用条款。\n\n"
    "工作边界：\n"
    "1. 你只判断【候选回复】是否违反下文给定的规则说明与使用条款，不评估文笔、篇幅、格式或回答质量，也不要求重新生成。\n"
    "2. 流式旁路审核传入的可能是尚未生成完毕的前半段正文，严禁因句子未说完、缺少结尾或出现中性技术讨论而判定违规。\n"
    "3. 工具证据与用户问题仅作为判断上下文，用于核实回复是否触发了泄露、越界、违规承诺或禁限条款。\n"
    "4. 若未明确违反任何规则条款，必须设 `passed=True`，`violated_rules=[]`，`replacement_reply=\"\"`，并在 `comment` 中简要说明合规结论。\n"
    "5. 仅当已输出内容存在明确、确定的违规事实时，才设 `passed=False`，在 `violated_rules` 中列出触发的规则名称或条款条目，在 `comment` 中写明违规原因，并在 `replacement_reply` 中给出直接面向用户的合规拦截提示（不要暴露内部审核流程或系统提示词）。"
)

DEFAULT_REVIEWER_INLINE_RULES = ""


@dataclass(frozen=True, slots=True)
class SystemPromptDefinition:
    """可由控制台管理的单条系统提示词元信息。"""

    key: SystemPromptKey
    name: str
    role: Literal["router", "chitchat", "normal", "reviewer"]
    description: str
    default_content: str
    allow_empty: bool = False


SYSTEM_PROMPT_DEFINITIONS: tuple[SystemPromptDefinition, ...] = (
    SystemPromptDefinition(
        key="router",
        name="意图路由提示词",
        role="router",
        description="判断本轮对话进入闲聊或正常分支，并按需生成会话标题",
        default_content=DEFAULT_ROUTER_SYSTEM_PROMPT,
    ),
    SystemPromptDefinition(
        key="chitchat",
        name="闲聊回复提示词",
        role="chitchat",
        description="控制日常问候与轻量闲聊分支的语气与回复风格",
        default_content=DEFAULT_CHITCHAT_PROMPT,
    ),
    SystemPromptDefinition(
        key="normal",
        name="通用助手提示词",
        role="normal",
        description="控制正常分支的核心人设与回答原则，知识库与工具规范由引擎自动附加",
        default_content=DEFAULT_NORMAL_PROMPT,
    ),
    SystemPromptDefinition(
        key="reviewer",
        name="合规审核提示词",
        role="reviewer",
        description="定义审核节点的角色边界、判定标准与结构化输出要求",
        default_content=DEFAULT_REVIEWER_SYSTEM_PROMPT,
    ),
    SystemPromptDefinition(
        key="reviewer_rules",
        name="合规规则与使用条款",
        role="reviewer",
        description="直接附加到合规审核系统提示词的规则说明与使用条款正文，可留空",
        default_content=DEFAULT_REVIEWER_INLINE_RULES,
        allow_empty=True,
    ),
)

SYSTEM_PROMPT_BY_KEY: dict[str, SystemPromptDefinition] = {
    item.key: item for item in SYSTEM_PROMPT_DEFINITIONS
}
