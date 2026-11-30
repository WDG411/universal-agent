from datetime import datetime, timezone
from typing import Annotated

from langchain.tools import tool
from langchain_core.tools import BaseTool
from pydantic import StringConstraints

from .hitl import ask_human
from .knowledge import search_knowledge_base


@tool
def get_current_time() -> str:
    """获取当前本地与 UTC 时间戳，用于回答与当前时间相关的问题。"""
    now = datetime.now().astimezone()
    return f"local={now.isoformat()} | utc={now.astimezone(timezone.utc).isoformat()}"


@tool
def add_numbers(a: float, b: float) -> float:
    """计算两个数的和。"""
    return a + b


@tool
def report_progress(
    text: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=400)],
) -> str:
    """向用户发布一句简短的执行进度说明。纯通知，不执行其他操作。"""
    return "进度已发送，继续完成任务。"


def get_default_tools() -> list[BaseTool]:
    """任务与知识库入口共用的工具集。"""
    return [get_current_time, add_numbers, ask_human, search_knowledge_base, report_progress]


def get_hitl_tools() -> list[BaseTool]:
    """最小 HITL 工具集"""
    return [ask_human]


__all__ = [
    "add_numbers",
    "ask_human",
    "get_current_time",
    "get_default_tools",
    "get_hitl_tools",
    "report_progress",
    "search_knowledge_base",
]
