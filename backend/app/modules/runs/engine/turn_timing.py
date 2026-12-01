# 记录用户轮次从开始到最终回答的耗时。检查点保存 wall-clock 起点和最终统计，历史与 SSE 共享。

import time

from langchain_core.messages import BaseMessage, HumanMessage

from app.modules.runs.engine.serialization import is_internal_message


# 寻找当前真实用户消息，内部的路由和审核提示不计算为新轮次。
def latest_user_message(messages: list[BaseMessage]) -> HumanMessage | None:
    return next(
        (msg for msg in reversed(messages) if isinstance(msg, HumanMessage) and not is_internal_message(msg)),
        None,
    )


# 从消息元数据读取已经完成的耗时，旧数据缺失时交给调用侧回退。
def turn_duration_ms(message: HumanMessage | None) -> int | None:
    value = message.additional_kwargs.get("turn_duration_ms") if message else None
    return value if type(value) is int and value >= 0 else None


# 复制用户消息并写入最终耗时，通过原消息 ID 让图归约更新已有记录。
def complete_turn_message(messages: list[BaseMessage]) -> HumanMessage | None:
    message = latest_user_message(messages)
    if message is None:
        return None
    metadata = message.additional_kwargs
    started = metadata.get("turn_started_at")
    if type(started) not in (int, float) or turn_duration_ms(message) is not None:
        return None
    return message.model_copy(update={
        "additional_kwargs": {**metadata, "turn_duration_ms": max(0, round((time.time() - started) * 1000))},
    })
