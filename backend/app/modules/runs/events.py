# 定义 SDK 无关的公开事件信封，图适配器填充事件，HTTP 路由再编码为 SSE。

from dataclasses import dataclass  # 引入 dataclass，供下文使用。
from typing import Any, Literal, NotRequired, TypedDict

RunEventName = Literal[  # 设置RunEventName。
    "run_start", "thread_title", "node_start", "node_end", "token", "answer", "progress",  # 附加这行文字到当前模板或固定值。
    "message_remove", "compliance_violation", "tool_call", "tool_result", "interrupt", "state_update", "error", "done",  # 附加这行文字到当前模板或固定值。
]  # 结束当前多行表达式。


class DoneFields(TypedDict):
    status: Literal["completed", "interrupted", "cancelled", "error"]
    duration_ms: NotRequired[int]
    final_message_id: NotRequired[str]


# event 是前端用于归约的协议名，data 保存此事件的业务字段和执行标识。
@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RunEvent:  # 定义 RunEvent 的数据结构与行为。
    event: RunEventName  # 声明event的类型约束。
    data: dict[str, Any]  # 声明data的类型约束。
