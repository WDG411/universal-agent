# 定义助手分支的系统行为、资料检索与进度工具约定。提示词内容会进入模型输入。

from app.common.prompts import DEFAULT_CHITCHAT_PROMPT, DEFAULT_NORMAL_PROMPT

NORMAL_PROMPT = DEFAULT_NORMAL_PROMPT

KNOWLEDGE_TOOL_POLICY = (
    "本轮已启用知识库。涉及资料查询或可能存在私有依据的问题，先调用 search_knowledge_base；纯通用计算或寒暄可直接回答。"
    "引用结论时在句末附上工具返回的短链接 [来源](#source-...)。"
    "仅当检索无结果时，先明确告知未在知识库中找到相关资料，再视情况结合通用知识补充。"
)

PROGRESS_TOOL_POLICY = (
    "多步操作或调用工具前，可先调用 report_progress 用用户语言简述当前步骤，勿在正文中复述，也勿透露内部参数或日志。短问答直接回复即可。"
)

CHITCHAT_PROMPT = DEFAULT_CHITCHAT_PROMPT
