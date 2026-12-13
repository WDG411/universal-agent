"""Lightweight async agent loop replacing LangGraph checkpoints with explicit message events."""

from __future__ import annotations

from collections.abc import AsyncIterator, Awaitable, Callable
from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class TurnDelta:
    kind: str  # "token" | "tool_call" | "tool_result" | "done"
    content: str = ""


TokenStreamFn = Callable[[str], AsyncIterator[str]]
PersistDoneFn = Callable[[str], Awaitable[None]]


async def run_text_turn(
    user_text: str,
    *,
    stream_llm: TokenStreamFn,
    on_complete: PersistDoneFn | None = None,
) -> AsyncIterator[TurnDelta]:
    """Stream tokens directly without graph checkpoint write locks."""
    chunks: list[str] = []
    async for token in stream_llm(user_text):
        chunks.append(token)
        yield TurnDelta(kind="token", content=token)
    full_reply = "".join(chunks)
    if on_complete is not None:
        await on_complete(full_reply)
    yield TurnDelta(kind="done", content=full_reply)
