# 声明通用助手可用工具的装配清单。工具描述参与模型决策，执行结果仍按工具协议归档。

from typing import Annotated  # 引入 Annotated，供下文使用。

from langchain.tools import tool  # 引入 tool，供下文使用。
from langchain_core.tools import BaseTool  # 引入 BaseTool，供下文使用。
from pydantic import StringConstraints  # 引入 StringConstraints，供下文使用。

from .hitl import ask_human  # 引入 ask_human，供下文使用。
from .knowledge import search_knowledge_base  # 引入 search_knowledge_base，供下文使用。


# 由模型主动提交一条适合展示的进度文本，后续由翻译器单独发布。
@tool  # 由 tool 为下方定义注册运行行为。
def report_progress(  # 声明 report_progress 入口，具体输入和返回值由签名约束。
    text: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=400)],  # 为调用传入 min_length。
) -> str:  # 使用str作为当前表达式的输入。
    """向用户发布一句简短的执行进度说明。纯通知，不执行其他操作。"""
    return "进度已发送，继续完成任务。"  # 返回「进度已发送，继续完成任务。」。


# 维护正常回复分支的完整工具清单。
def get_default_tools() -> list[BaseTool]:  # 维护正常回复分支的完整工具清单。
    """返回正常分支可调用的全部工具。"""
    return [ask_human, search_knowledge_base, report_progress]  # 返回有序列表。


__all__ = [  # 列出此模块明确对外提供的符号。
    "ask_human",  # 附加这行文字到当前模板或固定值。
    "get_default_tools",  # 附加这行文字到当前模板或固定值。
    "report_progress",  # 附加这行文字到当前模板或固定值。
    "search_knowledge_base",  # 附加这行文字到当前模板或固定值。
]  # 结束当前集合。
