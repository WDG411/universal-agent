import time

from langchain_core.messages import BaseMessage, HumanMessage

from app.agents.serialization import is_internal_message


def latest_user_message(messages: list[BaseMessage]) -> HumanMessage | None:
    return next(
        (msg for msg in reversed(messages) if isinstance(msg, HumanMessage) and not is_internal_message(msg)),
        None,
    )


def turn_duration_ms(message: HumanMessage | None) -> int | None:
    value = message.additional_kwargs.get("turn_duration_ms") if message else None
    return value if type(value) is int and value >= 0 else None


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
