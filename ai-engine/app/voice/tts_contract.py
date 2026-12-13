"""Bidirectional streaming CosyVoice2-0.5B TTS contract and micro-chunking policy."""

from __future__ import annotations

from dataclasses import dataclass


class TtsEngineUnavailableError(RuntimeError):
    """Raised explicitly when the requested voice engine fails (no silent fallback)."""


@dataclass(frozen=True, slots=True)
class MicroChunkPolicy:
    """First-packet micro-chunking for 4-6 char TTFA without waiting for punctuation."""

    first_chunk_min_chars: int = 4
    first_chunk_max_chars: int = 6
    follow_chunk_max_chars: int = 24


def split_streaming_deltas(tokens: list[str], policy: MicroChunkPolicy | None = None) -> list[str]:
    """Segment incoming LLM tokens into ultra-low-latency TTS micro-chunks."""
    cfg = policy or MicroChunkPolicy()
    out: list[str] = []
    buf = ""
    emitted_first = False
    punctuation = frozenset("，。！？；,.!?;：:\n")

    for tok in tokens:
        buf += tok
        while buf:
            if not emitted_first:
                if len(buf) >= cfg.first_chunk_min_chars:
                    cut = min(len(buf), cfg.first_chunk_max_chars)
                    out.append(buf[:cut])
                    buf = buf[cut:]
                    emitted_first = True
                    continue
                break

            split_idx = -1
            for idx, ch in enumerate(buf):
                if ch in punctuation:
                    split_idx = idx + 1
                    break
            if split_idx > 0:
                out.append(buf[:split_idx])
                buf = buf[split_idx:]
            elif len(buf) >= cfg.follow_chunk_max_chars:
                out.append(buf[: cfg.follow_chunk_max_chars])
                buf = buf[cfg.follow_chunk_max_chars :]
            else:
                break

    if buf:
        out.append(buf)
    return out
