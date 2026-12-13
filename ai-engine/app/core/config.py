"""Runtime configuration for ai-engine (Phase 0 skeleton)."""

from __future__ import annotations

from dataclasses import dataclass
import os


@dataclass(frozen=True, slots=True)
class EngineConfig:
    grpc_listen_addr: str = "127.0.0.1:18100"
    voice_rag_enabled: bool = False  # Voice dialogue is strictly pure-chat (no RAG)
    tts_allow_silent_fallback: bool = False  # Strict no-silent-cross-voice fallback
    tts_sample_rate: int = 24000
    cosyvoice_endpoint: str = "http://127.0.0.1:19880"

    @classmethod
    def from_env(cls) -> EngineConfig:
        return cls(
            grpc_listen_addr=os.getenv("AI_ENGINE_GRPC_ADDR", "127.0.0.1:18100").strip() or "127.0.0.1:18100",
            voice_rag_enabled=False,
            tts_allow_silent_fallback=False,
            tts_sample_rate=int(os.getenv("TTS_SAMPLE_RATE", "24000")),
            cosyvoice_endpoint=os.getenv("COSYVOICE_ENDPOINT", "http://127.0.0.1:19880").strip(),
        )
