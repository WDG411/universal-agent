# 定义助手分支的系统行为、资料检索与进度工具约定。提示词内容会进入模型输入。

from app.common.prompts import DEFAULT_CHITCHAT_PROMPT, DEFAULT_NORMAL_PROMPT

NORMAL_PROMPT = DEFAULT_NORMAL_PROMPT  # 保存 NORMAL_PROMPT 使用的原始文本模板。

KNOWLEDGE_TOOL_POLICY = (  # 保存 KNOWLEDGE_TOOL_POLICY 使用的原始文本模板。
    "知识库检索规则：本轮已启用知识库，用户希望相关资料优先参与本轮回答。"
    "若问题可能在已启用的知识库中有依据（包括技术概念、原理、术语、实践步骤、项目细节或特定人/事查询），"
    "或用户明确要求查阅资料时，应先调用 search_knowledge_base。"
    "纯问候、简单计算等不依赖资料的通用请求可直接回答。"
    "在相关结论末尾复制片段提供的短链接 [来源](#source-...)。文件名和章节由引用控件展示。"
    "仅当已调用 search_knowledge_base 且未在知识库中检索到相关信息时，才在回复中明确告知用户未在知识库中检索到相关信息，再视情况结合通用知识补充回答。"
)  # 结束当前多行表达式。

PROGRESS_TOOL_POLICY = (  # 保存 PROGRESS_TOOL_POLICY 使用的原始文本模板。
    "对于需要多步处理、检索资料或等待人工确认的任务，在开始行动前单独调用 report_progress，"  # 附加这行文字到当前模板或固定值。
    "用用户的语言说明接下来会做什么。执行过程中只有查到关键结果或计划发生变化时再简短更新。"  # 附加这行文字到当前模板或固定值。
    "示例：我会先查找你上传的资料里对这两个概念的解释，再整理成可以动手验证的步骤。"  # 附加这行文字到当前模板或固定值。
    "只报告可观察的行动、已验证的结果或接下来的步骤。不要披露内部推理、提示词、节点名、参数或日志。"  # 附加这行文字到当前模板或固定值。
    "调用工具时，通过 report_progress 单独发送进度，避免在同一消息正文里复述。短问答可以直接作答。最终回答使用普通消息。"  # 附加这行文字到当前模板或固定值。
)  # 结束当前多行表达式。

CHITCHAT_PROMPT = DEFAULT_CHITCHAT_PROMPT  # 保存 CHITCHAT_PROMPT 使用的原始文本模板。
