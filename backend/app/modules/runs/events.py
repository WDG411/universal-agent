# 定义 SDK 无关的公开事件信封，图适配器填充事件，HTTP 路由再编码为 SSE。

from dataclasses import dataclass
from typing import Any, Literal

RunEventName = Literal[
    "run_start", "thread_title", "node_start", "node_end", "token", "answer", "progress",
    "message_remove", "tool_call", "tool_result", "interrupt", "state_update", "error", "done",
]


# event 是前端用于归约的协议名，data 保存此事件的业务字段和执行标识。
@dataclass(frozen=True, slots=True)
class RunEvent:
    event: RunEventName
    data: dict[str, Any]
