"""免费 edge-tts 流式合成适配器与内置中文音色目录。"""

from __future__ import annotations

from collections.abc import AsyncGenerator, Callable
from dataclasses import dataclass

from ..audio_codec import SpeechProviderError
from .base import TtsRequest


@dataclass(frozen=True, slots=True)
class BuiltinEdgeVoice:
    id: str
    voice_name: str
    label: str
    preview_text: str


BUILTIN_EDGE_VOICES: tuple[BuiltinEdgeVoice, ...] = (
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-XiaoxiaoNeural",
        voice_name="zh-CN-XiaoxiaoNeural",
        label="晓晓",
        preview_text="你好，我是晓晓，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-YunxiNeural",
        voice_name="zh-CN-YunxiNeural",
        label="云希",
        preview_text="你好，我是云希，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-XiaoyiNeural",
        voice_name="zh-CN-XiaoyiNeural",
        label="晓伊",
        preview_text="你好，我是晓伊，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-YunjianNeural",
        voice_name="zh-CN-YunjianNeural",
        label="云健",
        preview_text="你好，我是云健，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-YunyangNeural",
        voice_name="zh-CN-YunyangNeural",
        label="云扬",
        preview_text="你好，我是云扬，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-YunxiaNeural",
        voice_name="zh-CN-YunxiaNeural",
        label="云夏",
        preview_text="你好，我是云夏，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-TW-HsiaoChenNeural",
        voice_name="zh-TW-HsiaoChenNeural",
        label="晓臻",
        preview_text="你好，我是晓臻，语气比较自然柔和，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-TW-YunJheNeural",
        voice_name="zh-TW-YunJheNeural",
        label="云哲",
        preview_text="你好，我是云哲，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-HK-HiuMaanNeural",
        voice_name="zh-HK-HiuMaanNeural",
        label="晓曼（粤语）",
        preview_text="你好，我系晓曼，你可以直接同我倾计。",
    ),
)
_EDGE_VOICE_BY_ID: dict[str, BuiltinEdgeVoice] = {v.id: v for v in BUILTIN_EDGE_VOICES}


def get_builtin_edge_voice(model_id: str) -> BuiltinEdgeVoice | None:
    return _EDGE_VOICE_BY_ID.get(model_id)


def _edge_rate_from_speed(speed: float) -> str:
    pct = round((speed - 1.0) * 100)
    return f"{pct:+d}%"


async def synthesize_edge_tts(
    voice_name: str,
    text: str,
    *,
    speed: float = 1.0,
) -> AsyncGenerator[bytes, None]:
    """使用免费 edge-tts 流式合成 MP3 音频，无需 API Key 与本地 GPU。"""
    try:
        import edge_tts
    except ImportError as exc:
        raise SpeechProviderError("后端尚未安装 edge-tts，请执行 pip install edge-tts") from exc

    try:
        communicate = edge_tts.Communicate(text=text, voice=voice_name, rate=_edge_rate_from_speed(speed))
        async for chunk in communicate.stream():
            if chunk.get("type") == "audio" and chunk.get("data"):
                yield bytes(chunk["data"])
    except Exception as exc:  # noqa: BLE001
        raise SpeechProviderError(f"语音合成失败：{exc}") from exc


class EdgeTtsAdapter:
    """基于 edge-tts 的 TtsAdapter 实现。"""

    media_type = "audio/mpeg"

    def __init__(
        self,
        voice_name: str,
        *,
        synthesizer: Callable[..., AsyncGenerator[bytes, None]] = synthesize_edge_tts,
    ) -> None:
        self._voice_name = voice_name
        self._synthesizer = synthesizer

    @property
    def name(self) -> str:
        return f"edge-tts:{self._voice_name}"

    def is_available(self) -> bool:
        return True

    def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        return self._synthesizer(self._voice_name, request.text, speed=request.speed)
