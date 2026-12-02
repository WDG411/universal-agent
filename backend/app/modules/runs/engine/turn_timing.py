# 记录用户轮次从开始到最终回答的耗时。检查点保存 wall-clock 起点和最终统计，历史与 SSE 共享。

import time  # 读取计时器或系统时钟。

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage

from app.modules.runs.engine.serialization import is_internal_message  # 引入 is_internal_message，供下文使用。


# 寻找当前真实用户消息，内部的路由和审核提示不计算为新轮次。
def latest_user_message(messages: list[BaseMessage]) -> HumanMessage | None:  # 寻找当前真实用户消息，内部的路由和审核提示不计算为新轮次。
    return next(  # 返回读取迭代器中的首个匹配值。
        (msg for msg in reversed(messages) if isinstance(msg, HumanMessage) and not is_internal_message(msg)),  # 为返回值组装当前分项。
        None,  # 使用固定值明确本项参数。
    )  # 结束 next 的参数列表。


def latest_assistant_reply(messages: list[BaseMessage]) -> AIMessage | None:
    for message in reversed(messages):
        if is_internal_message(message):
            continue
        if isinstance(message, HumanMessage):
            break
        if isinstance(message, AIMessage) and not message.tool_calls:
            return message
    return None


# 从消息元数据读取已经完成的耗时，旧数据缺失时交给调用侧回退。
def turn_duration_ms(message: HumanMessage | None) -> int | None:  # 从消息元数据读取已经完成的耗时，旧数据缺失时交给调用侧回退。
    value = message.additional_kwargs.get("turn_duration_ms") if message else None  # 按当前条件为value选择对应值。
    return value if type(value) is int and value >= 0 else None  # 返回按条件选取的结果。


# 复制用户消息并写入最终耗时，通过原消息 ID 让图归约更新已有记录。
def complete_turn_message(messages: list[BaseMessage]) -> HumanMessage | None:  # 复制用户消息并写入最终耗时，通过原消息 ID 让图归约更新已有记录。
    message = latest_user_message(messages)  # 提取最后一条真实用户消息，结果存入消息正文。
    if message is None:  # 仅当条件成立时执行：消息正文指向空值。
        return None  # 返回空值。
    metadata = message.additional_kwargs  # 设置metadata。
    started = metadata.get("turn_started_at")  # 查找指定键并允许按默认值处理缺失，结果存入started。
    if type(started) not in (int, float) or turn_duration_ms(message) is not None:  # 仅当条件成立时执行：type 的结果不在有序元组或turn_duration_ms 的结果不指向空值。
        return None  # 返回空值。
    return message.model_copy(update={  # 返回复制模型并应用更新。
        "additional_kwargs": {**metadata, "turn_duration_ms": max(0, round((time.time() - started) * 1000))},  # 将additional_kwargs加入当前映射。
    })  # 结束当前键值映射。
