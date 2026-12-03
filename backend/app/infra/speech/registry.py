from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

ASRModelFamily = Literal["paraformer"]
TTSModelFamily = Literal["cosyvoice", "qwen-audio-tts"]


@dataclass(frozen=True, slots=True)
class ASRModelSpec:
    """Declarative capability specification for an upstream ASR model."""

    name: str
    family: ASRModelFamily
    sample_rate: int = 16_000
    audio_format: str = "pcm"


@dataclass(frozen=True, slots=True)
class TTSModelSpec:
    """Declarative capability specification for an upstream TTS / voice-cloning model."""

    name: str
    family: TTSModelFamily
    sample_rate: int = 24_000
    audio_format: str = "mp3"
    enable_markdown_filter: bool = True


ASR_MODEL_SPECS: dict[str, ASRModelSpec] = {
    "paraformer-realtime-v2": ASRModelSpec(
        name="paraformer-realtime-v2",
        family="paraformer",
    ),
}

TTS_MODEL_SPECS: dict[str, TTSModelSpec] = {
    "cosyvoice-v3.5-flash": TTSModelSpec(
        name="cosyvoice-v3.5-flash",
        family="cosyvoice",
    ),
    "cosyvoice-v3.5-plus": TTSModelSpec(
        name="cosyvoice-v3.5-plus",
        family="cosyvoice",
    ),
    "cosyvoice-v3-flash": TTSModelSpec(
        name="cosyvoice-v3-flash",
        family="cosyvoice",
    ),
    "cosyvoice-v3-plus": TTSModelSpec(
        name="cosyvoice-v3-plus",
        family="cosyvoice",
    ),
    "qwen-audio-3.1-tts-flash": TTSModelSpec(
        name="qwen-audio-3.1-tts-flash",
        family="qwen-audio-tts",
    ),
    "qwen-audio-3.1-tts-plus": TTSModelSpec(
        name="qwen-audio-3.1-tts-plus",
        family="qwen-audio-tts",
    ),
}

SUPPORTED_ASR_MODELS: frozenset[str] = frozenset(ASR_MODEL_SPECS)
SUPPORTED_TTS_MODELS: frozenset[str] = frozenset(TTS_MODEL_SPECS)


def get_asr_spec(model: str) -> ASRModelSpec | None:
    return ASR_MODEL_SPECS.get(model)


def get_tts_spec(model: str) -> TTSModelSpec | None:
    return TTS_MODEL_SPECS.get(model)
