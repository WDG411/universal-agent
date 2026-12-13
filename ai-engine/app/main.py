"""Entrypoint for agent-react v2 Python ai-engine."""

from __future__ import annotations

from app.core.config import EngineConfig


def main() -> int:
    cfg = EngineConfig.from_env()
    print(
        f"agent-react v2 ai-engine ready (grpc={cfg.grpc_listen_addr}, "
        f"voice_rag={cfg.voice_rag_enabled}, sample_rate={cfg.tts_sample_rate})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
