"""本地独立 GPU TTS（Qwen3-TTS HTTP 服务）流式合成适配器与内置音色目录。"""

from __future__ import annotations

from collections.abc import AsyncGenerator
from dataclasses import dataclass

import httpx

from ..http_client import EndpointCircuitBreaker, LocalSpeechHttpClient
from .base import SpeechEmptyAudioError, TtsRequest


@dataclass(frozen=True, slots=True)
class BuiltinLocalTtsVoice:
    id: str
    speaker: str
    label: str
    language: str
    preview_text: str
    instruct: str | None = None


BUILTIN_LOCAL_TTS_VOICES: tuple[BuiltinLocalTtsVoice, ...] = (
    BuiltinLocalTtsVoice(
        id="local:cosyvoice2:my_voice",
        speaker="my_voice",
        label="专属音色 · 自然对话（CosyVoice2 GPU）",
        language="Chinese",
        preview_text="你好，我是你的专属语音助手，现在已经切换到 CosyVoice2 实时流式合成。",
    ),
    BuiltinLocalTtsVoice(
        id="local:cosyvoice2:my_voice_calm",
        speaker="my_voice_calm",
        label="专属音色 · 舒缓讲述（CosyVoice2 GPU）",
        language="Chinese",
        preview_text="你好，这是一段舒缓自然的音色试听，希望能带来更轻松的对话体验。",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:serena",
        speaker="serena",
        label="Serena（GPU 温柔女声）",
        language="Chinese",
        preview_text="你好，我是 Serena，你可以直接跟我聊天，我会用温柔自然的语气回复你。",
        instruct="温柔、自然、亲切的对话语气",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:aiden",
        speaker="aiden",
        label="Aiden（GPU 阳光男声）",
        language="English",
        preview_text="Hi there, I am Aiden, ready to help you with anything you need.",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:ono_anna",
        speaker="ono_anna",
        label="Ono Anna（GPU 日语女声）",
        language="Japanese",
        preview_text="こんにちは、オノ・アンナです。どうぞよろしくお願いします。",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:sohee",
        speaker="sohee",
        label="Sohee（GPU 韩语女声）",
        language="Korean",
        preview_text="안녕하세요, 소희입니다. 무엇을 도와드릴까요?",
    ),
)
_LOCAL_TTS_VOICE_BY_ID: dict[str, BuiltinLocalTtsVoice] = {v.id: v for v in BUILTIN_LOCAL_TTS_VOICES}


def get_builtin_local_tts_voice(model_id: str) -> BuiltinLocalTtsVoice | None:
    return _LOCAL_TTS_VOICE_BY_ID.get(model_id)


class LocalQwenTtsAdapter:
    """对接独立本地 GPU Qwen3-TTS HTTP 服务（/v1/tts）的 TtsAdapter 实现。"""

    media_type = "audio/wav"

    def __init__(
        self,
        *,
        base_url: str,
        speaker: str,
        language: str = "Chinese",
        instruct: str | None = None,
        api_token: str = "",
        connect_timeout: float = 3.0,
        read_timeout: float = 60.0,
        transport: httpx.AsyncBaseTransport | None = None,
        circuit_breaker: EndpointCircuitBreaker | None = None,
    ) -> None:
        self._speaker = speaker.strip()
        self._language = language.strip() or "Chinese"
        self._instruct = instruct.strip() if instruct and instruct.strip() else None
        self._http = LocalSpeechHttpClient(
            base_url=base_url,
            service_name="本地 GPU TTS",
            unconfigured_message="未配置本地 GPU TTS 服务地址（LOCAL_TTS_URL）",
            api_token=api_token,
            connect_timeout=connect_timeout,
            read_timeout=read_timeout,
            transport=transport,
            circuit_breaker=circuit_breaker,
        )

    @property
    def name(self) -> str:
        return f"qwen3-tts:{self._speaker}"

    def is_available(self) -> bool:
        return self._http.is_available()

    async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        text = request.text.strip()
        if not text:
            raise SpeechEmptyAudioError("合成文本为空")

        payload: dict[str, object] = {
            "text": text,
            "voice": self._speaker,
            "language": self._language,
            "format": "wav",
            "speed": round(float(request.speed), 2),
        }
        if self._instruct:
            payload["instruct"] = self._instruct

        async for chunk in self._http.stream_post(
            "/v1/tts",
            json=payload,
            headers={"Content-Type": "application/json"},
            chunk_size=4_096,
            error_prefix="本地 GPU TTS 合成失败",
            empty_audio_message="本地 GPU TTS 未返回任何音频数据",
        ):
            yield chunk
