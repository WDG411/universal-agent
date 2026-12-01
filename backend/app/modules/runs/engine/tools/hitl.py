# 封装 LangGraph interrupt 工具。统一提问、选项与多选能力，同时把用户决定以工具结果交还给模型。

from typing import Any

from langchain.tools import tool
from langgraph.types import interrupt


# 把人工提交的选项和补充说明转换成模型可以消费的文本。
def _extract_user_reply(decision: Any) -> str:
    """从 resume 回传的数据中提取用户选择的选项与自由输入意见，返回给 LLM"""
    if not isinstance(decision, dict):
        return f"用户意见：{decision}"

    data = decision.get("data")
    if isinstance(data, dict):
        selected = data.get("selected")
        text = str(data.get("text") or "").strip()

        parts: list[str] = []
        if isinstance(selected, list) and selected:
            parts.append(f"选择的选项：{', '.join(str(item) for item in selected)}")
        if text:
            parts.append(f"补充意见：{text}")
        if parts:
            return "；".join(parts)

    return f"用户回复：{data if data is not None else decision}"


# 在图中声明人工输入点。恢复时 interrupt 返回对应决定，再生成工具结果。
@tool
def ask_human(
    question: str,
    title: str = "需要你的意见",
    options: list[str] | None = None,
    multi_select: bool = False,
) -> str:
    """在决策、规划或存在多种可能方案时，向用户询问具体意见或提供选项让用户选择。

    调用后当前执行会挂起，等待用户在前端交互卡片中选择或输入回复后再继续推理。

    Args:
        question: 向用户提出的具体问题。
        title: 交互卡片标题，简明扼要。
        options: 可选的候选项列表（如 ["轻松休闲", "深度徒步", "美食打卡"]），供用户点选。
        multi_select: 是否允许用户多选，默认 False（单选）。
    """
    decision = interrupt(
        {
            "kind": "input",
            "title": title,
            "description": question,
            "payload": {
                "question": question,
                "options": options or [],
                "multi_select": multi_select,
            },
        }
    )
    return _extract_user_reply(decision)
