"""阿里云百炼平台全量 132 个免费额度模型目录与初始满额配额及有效期定义（导入时按完整初始额度与起算日计算到期时间）。"""

from dataclasses import dataclass

from .schemas import CatalogModelKind


@dataclass(frozen=True, slots=True)
class BailianModelPreset:
    upstream_name: str
    kind: CatalogModelKind
    dimensions: int | None = None
    quota_total: int | None = None
    quota_unit: str | None = None
    quota_reset_policy: str | None = None  # "monthly" | "once"
    quota_validity_days: int | None = None  # 非月度重置模型从导入起算的有效天数（如 90 / 180 天）


# ---------------------------------------------------------------------------
# 1. 大语言模型（27）+ 多模态模型（5）= 32 个对话类模型，初始免费额度统一 1M tokens / 90 天
# ---------------------------------------------------------------------------
_CHAT_MODELS: tuple[BailianModelPreset, ...] = tuple(
    BailianModelPreset(
        name, "chat", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90,
    )
    for name in (
        # 大语言模型（27）
        "gui-plus",
        "qwen4-max",
        "qwen-mt-lite",
        "qwen3.7-plus",
        "tongyi-intent-detect-v3",
        "decision-model",
        "qwen3-vl-plus",
        "qwen-mt-flash",
        "tongyi-xiaomi-analysis-flash",
        "glm-5.4",
        "kimi-k3.1-pro",
        "qwen-mt-plus",
        "deepseek-v4-pro-0813",
        "glm-5.3",
        "MiniMax-M2.5",
        "qwen-plus-character",
        "qwen-flash-character",
        "tongyi-xiaomi-analysis-pro",
        "qwen3.8-27b",
        "qwen3.5-35b-a3b",
        "deepseek-v4.1-flash",
        "qwen3.5-ocr",
        "qwen4-35b-a3b",
        "qwen3.8-flash",
        "qwen-vl-ocr",
        "qwen3.8-2.4t-a95b",
        "qwen3.8-max",
        # 多模态模型（5）
        "qwen-mt-uni",
        "qwen3.5-omni-plus-realtime",
        "qwen3.8-omni-flash",
        "qwen3.5-omni-plus",
        "qwen3.8-omni-flash-realtime",
    )
)

# ---------------------------------------------------------------------------
# 2. 视觉模型（18）：生图 / 图编辑 / 生视频 / 视频风格转换（90 天）
# ---------------------------------------------------------------------------
_VISION_MODELS: tuple[BailianModelPreset, ...] = (
    BailianModelPreset("qwen-mt-image", "vision", quota_total=100, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-image-3.0", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("happyhorse-1.0-video-edit", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("happyhorse-1.1-r2v", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("z-image-turbo", "vision", quota_total=100, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("video-style-transform", "vision", quota_total=600, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("happyhorse-1.1-t2v", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("videoretalk", "vision", quota_total=1_800, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-image-3.0-pro", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-mt-image-2.0", "vision", quota_total=100, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("happyhorse-1.1-i2v", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("wanx-style-repaint-v1", "vision", quota_total=500, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-image-2.1-pro", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("wanx-sketch-to-image-lite", "vision", quota_total=500, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-image-2.1-turbo", "vision", quota_total=10, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("wanx-poster-generation-v1", "vision", quota_total=500, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("wanx-virtualmodel", "vision", quota_total=500, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("wanx-x-painting", "vision", quota_total=500, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
)

# ---------------------------------------------------------------------------
# 3. 语音模型（72）：43 个 Sambert + 8 个其他 TTS + 21 个 ASR/实时语音
# ---------------------------------------------------------------------------
_SAMBERT_TTS_NAMES: tuple[str, ...] = (
    "sambert-zhide-v1",
    "sambert-zhida-v1",
    "sambert-zhishu-v1",
    "sambert-zhiyue-v1",
    "sambert-eva-v1",
    "sambert-beth-v1",
    "sambert-zhiye-v1",
    "sambert-zhiya-v1",
    "sambert-indah-v1",
    "sambert-cindy-v1",
    "sambert-zhiying-v1",
    "sambert-zhistella-v1",
    "sambert-perla-v1",
    "sambert-zhihao-v1",
    "sambert-zhilun-v1",
    "sambert-zhichu-v1",
    "sambert-zhimao-v1",
    "sambert-zhigui-v1",
    "sambert-zhinan-v1",
    "sambert-zhixiao-v1",
    "sambert-zhimo-v1",
    "sambert-zhiming-v1",
    "sambert-brian-v1",
    "sambert-betty-v1",
    "sambert-donna-v1",
    "sambert-zhiru-v1",
    "sambert-hanna-v1",
    "sambert-zhiqi-v1",
    "sambert-zhiting-v1",
    "sambert-zhiyuan-v1",
    "sambert-zhixiang-v1",
    "sambert-zhifei-v1",
    "sambert-zhijia-v1",
    "sambert-clara-v1",
    "sambert-waan-v1",
    "sambert-camila-v1",
    "sambert-zhiwei-v1",
    "sambert-zhijing-v1",
    "sambert-cally-v1",
    "sambert-zhimiao-emo-v1",
    "sambert-zhiqian-v1",
    "sambert-zhishuo-v1",
    "sambert-zhina-v1",
)

SPEECH_PRESETS: tuple[BailianModelPreset, ...] = (
    # 每月 1 日重置 30K 字符的 Sambert 系统音色（43）
    *(
        BailianModelPreset(name, "tts", quota_total=30_000, quota_unit="chars", quota_reset_policy="monthly")
        for name in _SAMBERT_TTS_NAMES
    ),
    # 其他 TTS / 声音复刻模型（8，90 天）
    BailianModelPreset("qwen3-tts-flash-realtime", "tts", quota_total=10_000, quota_unit="chars", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-voice-enrollment", "tts", quota_total=1_000, quota_unit="calls", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-tts-plus", "tts", quota_total=10_000, quota_unit="chars", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-tts-next", "tts", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-tts-flash", "tts", quota_total=10_000, quota_unit="chars", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-tts-flash", "tts", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("cosyvoice-v3.5-plus", "tts", quota_total=10_000, quota_unit="chars", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("cosyvoice-v3.5-flash", "tts", quota_total=10_000, quota_unit="chars", quota_reset_policy="once", quota_validity_days=90),
    # 每月 1 日重置 36K 秒的 Paraformer ASR 模型（4）
    BailianModelPreset("paraformer-v2", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="monthly"),
    BailianModelPreset("paraformer-realtime-8k-v2", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="monthly"),
    BailianModelPreset("paraformer-realtime-v2", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="monthly"),
    BailianModelPreset("paraformer-8k-v2", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="monthly"),
    # 36K 秒初始免费额度的 ASR / 实时语音模型（8，其中 qwen3-asr-flash 为 180 天，其余 90 天）
    BailianModelPreset("qwen-audio-3.1-live", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("fun-asr", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-asr-flash", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=180),
    BailianModelPreset("qwen3-asr-flash-realtime", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("fun-asr-flash-8k-realtime", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("fun-asr-realtime", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-asr-flash-filetrans", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("fun-asr-flash-2026-06-15", "asr", quota_total=36_000, quota_unit="seconds", quota_reset_policy="once", quota_validity_days=90),
    # 1M tokens 初始免费额度的语音识别 / 实时翻译 / 音频理解模型（9，90 天）
    BailianModelPreset("qwen-audio-3.1-realtime-flash", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-asr-flash-streaming", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3.8-livetranslate-flash-realtime", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-asr-flash-filetrans", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-asr-flash-message", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-captioner", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-livetranslate-flash", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-asr-flash", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen-audio-3.1-realtime-plus", "asr", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
)

# ---------------------------------------------------------------------------
# 4. 向量与重排模型（10）：7 个向量模型 + 3 个重排模型（90 天）
# ---------------------------------------------------------------------------
_VECTOR_MODELS: tuple[BailianModelPreset, ...] = (
    BailianModelPreset("tongyi-embedding-vision-flash", "embedding", 1024, quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-vl-embedding", "embedding", 1024, quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3.7-text-embedding-flash", "embedding", 1024, quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("tongyi-embedding-vision-plus", "embedding", 1024, quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3.7-text-embedding", "embedding", 1024, quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("text-embedding-v4", "embedding", 1024, quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("text-embedding-async-v2", "embedding", 1024, quota_total=20_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-rerank", "rerank", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3.7-text-rerank", "rerank", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
    BailianModelPreset("qwen3-vl-rerank", "rerank", quota_total=1_000_000, quota_unit="tokens", quota_reset_policy="once", quota_validity_days=90),
)

# 百炼全量 132 个免费额度模型清单（32 chat + 18 vision + 72 speech + 10 embedding/rerank = 132）
BAILIAN_MODEL_PRESETS: tuple[BailianModelPreset, ...] = (
    *_CHAT_MODELS,
    *_VISION_MODELS,
    *SPEECH_PRESETS,
    *_VECTOR_MODELS,
)

BAILIAN_FREE_QUOTA_BY_NAME: dict[str, BailianModelPreset] = {
    preset.upstream_name.lower(): preset for preset in BAILIAN_MODEL_PRESETS
}
