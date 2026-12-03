"""Models whose Bailian APIs match the application's existing adapters."""

from dataclasses import dataclass

from app.infra.speech import BAILIAN_SPEECH_PRESETS

from .schemas import CatalogModelKind


@dataclass(frozen=True, slots=True)
class BailianModelPreset:
    upstream_name: str
    kind: CatalogModelKind
    dimensions: int | None = None


SPEECH_PRESETS = tuple(
    BailianModelPreset(name, kind)
    for kind, names in BAILIAN_SPEECH_PRESETS.items()
    for name in sorted(names)
)

# Beijing introductory quota list, checked against the corresponding API.
# https://help.aliyun.com/zh/model-studio/model-pricing
BAILIAN_MODEL_PRESETS = (
    *(BailianModelPreset(name, "chat") for name in (
        "qwen4-max",
        "qwen3.8-max",
        "qwen3.8-flash",
        "qwen3.8-2.4t-a95b",
        "qwen3.8-27b",
        "qwen3.7-plus",
        "qwen3-vl-plus",
        "qwen-plus-2025-01-12",
        "qwen-plus-2024-12-20",
        "deepseek-v4.1-flash",
        "deepseek-v4-pro-0813",
        "deepseek-v4-flash-0731",
        "deepseek-r1-distill-llama-70b",
        "kimi-k3.1-pro",
        "kimi-k2.7-code",
        "glm-5.3",
        "MiniMax-M2.5",
    )),
    BailianModelPreset("qwen3.7-text-embedding", "embedding", 1024),
    BailianModelPreset("qwen3.7-text-embedding-flash", "embedding", 1024),
    BailianModelPreset("text-embedding-v4", "embedding", 1024),
    BailianModelPreset("qwen3.7-text-rerank", "rerank"),
    BailianModelPreset("qwen3-rerank", "rerank"),
    *SPEECH_PRESETS,
)
