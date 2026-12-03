from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

ASRProtocol = Literal["duplex", "native-http", "compatible-http"]
TTSModelFamily = Literal["cosyvoice", "qwen-audio-tts", "sambert"]


@dataclass(frozen=True, slots=True)
class ASRModelSpec:
    """Declarative capability specification for an upstream ASR model."""

    name: str
    sample_rate: int = 16_000
    protocol: ASRProtocol = "duplex"


@dataclass(frozen=True, slots=True)
class TTSModelSpec:
    """Declarative capability specification for an upstream TTS / voice-cloning model."""

    name: str
    family: TTSModelFamily
    sample_rate: int = 24_000
    # When present, the model already identifies a system voice and needs no enrollment.
    system_preview: str | None = None


ASR_MODEL_SPECS = {
    spec.name: spec for spec in (
        ASRModelSpec("paraformer-realtime-v2"),
        ASRModelSpec("paraformer-realtime-8k-v2", sample_rate=8_000),
        ASRModelSpec("fun-asr-realtime"),
        ASRModelSpec("fun-asr-flash-8k-realtime", sample_rate=8_000),
        ASRModelSpec("qwen-audio-3.1-asr-flash-streaming"),
        ASRModelSpec("qwen-audio-3.1-asr-flash-message"),
        ASRModelSpec("qwen-audio-3.1-asr-flash", protocol="native-http"),
        ASRModelSpec("fun-asr-flash-2026-06-15", protocol="native-http"),
        ASRModelSpec("qwen3-asr-flash", protocol="compatible-http"),
    )
}

# Sambert encodes the voice in the model ID. Keep explicit names rather than
# accepting every Sambert-like string in the model console.
_SAMBERT_ZH = (
    "zhichu", "zhida", "zhide", "zhifei", "zhigui", "zhihao", "zhijia", "zhijing",
    "zhilun", "zhimao", "zhimiao-emo", "zhiming", "zhimo", "zhina", "zhinan",
    "zhiqi", "zhiqian", "zhiru", "zhishu", "zhishuo", "zhistella", "zhiting",
    "zhiwei", "zhixiang", "zhixiao", "zhiya", "zhiye", "zhiying", "zhiyuan", "zhiyue",
)
_SAMBERT_EN = ("beth", "betty", "brian", "cally", "cindy", "donna", "eva")
_SAMBERT_PREVIEWS = {
    **dict.fromkeys(_SAMBERT_ZH, "你好，我是你的 AI 助手。"),
    **dict.fromkeys(_SAMBERT_EN, "Hello, I am your AI assistant."),
    "camila": "Hola, soy tu asistente de inteligencia artificial.",
    "clara": "Bonjour, je suis votre assistant vocal.",
    "hanna": "Hallo, ich bin dein Sprachassistent.",
    "indah": "Halo, saya asisten suara Anda.",
    "perla": "Ciao, sono il tuo assistente vocale.",
    "waan": "สวัสดี ฉันคือผู้ช่วยเสียงของคุณ",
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
    **{
        name: TTSModelSpec(name, "sambert", sample_rate=16_000, system_preview=preview)
        for voice, preview in _SAMBERT_PREVIEWS.items()
        for name in (f"sambert-{voice}-v1",)
    },
}

SUPPORTED_ASR_MODELS: frozenset[str] = frozenset(ASR_MODEL_SPECS)
SUPPORTED_TTS_MODELS: frozenset[str] = frozenset(TTS_MODEL_SPECS)

# The batch contains the supported IDs in the supplied quota export. The older
# CosyVoice v3 variants remain available for manual entry and existing profiles.
BAILIAN_SPEECH_PRESETS: dict[Literal["asr", "tts"], frozenset[str]] = {
    "asr": SUPPORTED_ASR_MODELS,
    "tts": SUPPORTED_TTS_MODELS - {"cosyvoice-v3-flash", "cosyvoice-v3-plus"},
}


def get_asr_spec(model: str) -> ASRModelSpec | None:
    return ASR_MODEL_SPECS.get(model)


def get_tts_spec(model: str) -> TTSModelSpec | None:
    return TTS_MODEL_SPECS.get(model)
