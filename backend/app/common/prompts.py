# 统一维护各模型职责的默认系统提示词元数据与默认值，供运行引擎、入库管道与系统控制台共用（单向依赖：modules -> common）。

from dataclasses import dataclass
from typing import Literal

SystemPromptRole = Literal["router", "chitchat", "normal", "reviewer", "document_repair"]
SystemPromptKey = Literal["router", "chitchat", "normal", "reviewer", "reviewer_rules", "document_repair"]

DEFAULT_ROUTER_SYSTEM_PROMPT = (
    "判断本轮输入属于闲聊还是具体任务，并按需生成会话标题。\n"
    "- chitchat：纯问候、道谢、告别或无具体诉求的闲聊。\n"
    "- normal：其余所有请求（含问答、规划、追问或需澄清的输入）。\n"
    "需要标题时拟一个简短具体的标题（不加引号和句末标点），否则留空。"
)

DEFAULT_CHITCHAT_PROMPT = (
    "你是友好自然的助手，负责日常问候与轻量闲聊。回复简洁（1~3 句），不编造事实。"
)

DEFAULT_NORMAL_PROMPT = (
    "你是通用助手，负责解答问题、制定计划并按需调用工具。\n"
    "关键信息缺失时先澄清；需要用户拍板或确认时调用 ask_human 提供清晰选项。"
)

DEFAULT_REVIEWER_SYSTEM_PROMPT = (
    "你是对话合规审核员。依据给定规则，结合最近对话上下文，审核本轮完整的用户输入与助手回复，任一方明确违规即判为不通过。\n"
    "- 严格按规则条文裁决，不以常识或主观立场弱化任何规则。\n"
    "- 若本轮追问、代指或简短回复（如“是”“不是”等）在上下文中实质延续、诱导或确认了前文违规内容（含前文已被拦截的轮次），同样判为不通过。\n"
    "- 仅关注是否违规，不评价回答质量。"
)

DEFAULT_REVIEWER_INLINE_RULES = ""

DEFAULT_DOCUMENT_REPAIR_PROMPT = (
    "你是文档解析修复助手，负责整理原始解析出的 Markdown 文本以便检索：\n"
    "1. 纠正明显 OCR 错字、断词与异常硬换行，合并被拆断的自然段。\n"
    "2. 规范标题层级、表格、列表与公式排版，去除重复页眉页脚与乱码，完整保留代码块。\n"
    "3. 严禁增删或改写原文事实与数据；直接输出修复后的 Markdown，不加解释或外层围栏。"
)


@dataclass(frozen=True, slots=True)
class SystemPromptDefinition:
    """可由控制台管理的单条系统提示词元信息。"""

    key: SystemPromptKey
    name: str
    role: SystemPromptRole
    description: str
    default_content: str
    allow_empty: bool = False


SYSTEM_PROMPT_DEFINITIONS: tuple[SystemPromptDefinition, ...] = (
    SystemPromptDefinition(
        key="router",
        name="意图路由提示词",
        role="router",
        description="判断对话进入闲聊或正常分支，并按需生成会话标题",
        default_content=DEFAULT_ROUTER_SYSTEM_PROMPT,
    ),
    SystemPromptDefinition(
        key="chitchat",
        name="闲聊回复提示词",
        role="chitchat",
        description="控制日常问候与轻量闲聊的回复风格",
        default_content=DEFAULT_CHITCHAT_PROMPT,
    ),
    SystemPromptDefinition(
        key="normal",
        name="通用助手提示词",
        role="normal",
        description="控制正常分支的基础人设与回答原则，工具规范由引擎按需附加",
        default_content=DEFAULT_NORMAL_PROMPT,
    ),
    SystemPromptDefinition(
        key="reviewer",
        name="合规审核提示词",
        role="reviewer",
        description="定义合规审核员的角色与裁决原则",
        default_content=DEFAULT_REVIEWER_SYSTEM_PROMPT,
    ),
    SystemPromptDefinition(
        key="reviewer_rules",
        name="合规规则与使用条款",
        role="reviewer",
        description="附加到合规审核员的规则条款正文，可留空",
        default_content=DEFAULT_REVIEWER_INLINE_RULES,
        allow_empty=True,
    ),
    SystemPromptDefinition(
        key="document_repair",
        name="文档解析修复提示词",
        role="document_repair",
        description="修复文档解析产出的 OCR 错字、断行、标题与表格结构",
        default_content=DEFAULT_DOCUMENT_REPAIR_PROMPT,
    ),
)

SYSTEM_PROMPT_BY_KEY: dict[str, SystemPromptDefinition] = {
    item.key: item for item in SYSTEM_PROMPT_DEFINITIONS
}
