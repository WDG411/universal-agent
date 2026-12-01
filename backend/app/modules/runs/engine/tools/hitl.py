# 封装 LangGraph interrupt 工具。统一提问、选项与多选能力，同时把用户决定以工具结果交还给模型。

from typing import Any  # 引入 Any，供下文使用。

from langchain.tools import tool  # 引入 tool，供下文使用。
from langgraph.types import interrupt  # 引入 interrupt，供下文使用。


# 把人工提交的选项和补充说明转换成模型可以消费的文本。
def _extract_user_reply(decision: Any) -> str:  # 把人工提交的选项和补充说明转换成模型可以消费的文本。
    """从 resume 回传的数据中提取用户选择的选项与自由输入意见，返回给 LLM"""
    if not isinstance(decision, dict):  # 仅当条件成立时执行：未满足isinstance 的结果。
        return f"用户意见：{decision}"  # 返回带运行值的文本。

    data = decision.get("data")  # 查找指定键并允许按默认值处理缺失，结果存入data。
    if isinstance(data, dict):  # 仅当条件成立时执行：isinstance 的结果。
        selected = data.get("selected")  # 查找指定键并允许按默认值处理缺失，结果存入selected。
        text = str(data.get("text") or "").strip()  # 清理边缘的字符，结果存入text。

        parts: list[str] = []  # 设置parts并声明其类型。
        if isinstance(selected, list) and selected:  # 仅当条件成立时执行：isinstance 的结果且selected。
            parts.append(f"选择的选项：{', '.join(str(item) for item in selected)}")  # 把当前项追加到末尾。
        if text:  # 仅当条件成立时执行：text。
            parts.append(f"补充意见：{text}")  # 把当前项追加到末尾。
        if parts:  # 仅当条件成立时执行：parts。
            return "；".join(parts)  # 返回用指定分隔符拼接内容。

    return f"用户回复：{data if data is not None else decision}"  # 返回带运行值的文本。


# 在图中声明人工输入点。恢复时 interrupt 返回对应决定，再生成工具结果。
@tool  # 由 tool 为下方定义注册运行行为。
def ask_human(  # 声明 ask_human 入口，具体输入和返回值由签名约束。
    question: str,  # 接收参数 question，类型由签名约束。
    title: str = "需要你的意见",  # 传入展示标题。
    options: list[str] | None = None,  # 接收参数 options，类型由签名约束。
    multi_select: bool = False,  # 接收参数 multi_select，类型由签名约束。
) -> str:  # 使用str作为当前表达式的输入。
    """在决策、规划或存在多种可能方案时，向用户询问具体意见或提供选项让用户选择。

    调用后当前执行会挂起，等待用户在前端交互卡片中选择或输入回复后再继续推理。

    Args:
        question: 向用户提出的具体问题。
        title: 交互卡片标题，简明扼要。
        options: 可选的候选项列表（如 ["轻松休闲", "深度徒步", "美食打卡"]），供用户点选。
        multi_select: 是否允许用户多选，默认 False（单选）。
    """
    decision = interrupt(  # interrupt 的结果，结果存入结构化决定。
        {  # 补充当前集合的这一项。
            "kind": "input",  # 将类型标识加入当前映射。
            "title": title,  # 将展示标题加入当前映射。
            "description": question,  # 将可读约束说明加入当前映射。
            "payload": {  # 将结构化载荷加入当前映射。
                "question": question,  # 将question加入当前映射。
                "options": options or [],  # 将options加入当前映射。
                "multi_select": multi_select,  # 将multi_select加入当前映射。
            },  # 结束当前键值映射。
        }  # 结束当前键值映射。
    )  # 结束 interrupt 的参数列表。
    return _extract_user_reply(decision)  # 返回_extract_user_reply 的结果。
