"""本地独立 GPU TTS（Qwen3-TTS HTTP 服务）流式合成适配器与内置音色目录。"""

from __future__ import annotations

from collections.abc import AsyncGenerator
from dataclasses import dataclass

import httpx

from ..audio_codec import SpeechProviderError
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
        id="local:qwen3-tts:vivian",
        speaker="vivian",
        label="Vivian（GPU 清晰女声）",
        language="Chinese",
        preview_text="你好，我是 Vivian，正在使用本地 GPU 音色为你播报。",
        instruct="自然、清晰、温和的播报语气",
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
        id="local:qwen3-tts:uncle_fu",
        speaker="uncle_fu",
        label="Uncle Fu（GPU 沉稳男声）",
        language="Chinese",
        preview_text="你好，我是 Uncle Fu，声音沉稳清晰，随时准备为你解答问题。",
        instruct="沉稳、自然、清晰的讲述语气",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:dylan",
        speaker="dylan",
        label="Dylan（GPU 北京男声）",
        language="Chinese",
        preview_text="你好，我是 Dylan，咱们可以直接开始聊。",
        instruct="自然轻松的日常对话语气",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:eric",
        speaker="eric",
        label="Eric（GPU 四川男声）",
        language="Chinese",
        preview_text="你好，我是 Eric，有啥子需要帮忙的直接说。",
        instruct="自然生动的口语语气",
    ),
    BuiltinLocalTtsVoice(
        id="local:qwen3-tts:ryan",
        speaker="ryan",
        label="Ryan（GPU 英文男声）",
        language="English",
        preview_text="Hello, I am Ryan, speaking from your local GPU voice engine.",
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
    ) -> None:
        self._base_url = base_url.strip().rstrip("/")
        self._speaker = speaker.strip()
        self._language = language.strip() or "Chinese"
        self._instruct = instruct.strip() if instruct and instruct.strip() else None
        self._api_token = api_token.strip()
        self._connect_timeout = connect_timeout
        self._read_timeout = read_timeout
        self._transport = transport

    @property
    def name(self) -> str:
        return f"qwen3-tts:{self._speaker}"

    def is_available(self) -> bool:
        return bool(self._base_url)

    async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        if not self._base_url:
            raise SpeechProviderError("未配置本地 GPU TTS 服务地址（LOCAL_TTS_URL）")
        text = request.text.strip()
        if not text:
            raise SpeechEmptyAudioError("合成文本为空")

        headers: dict[str, str] = {"Content-Type": "application/json"}
        if self._api_token:
            headers["Authorization"] = f"Bearer {self._api_token}"

        payload: dict[str, object] = {
            "text": text,
            "voice": self._speaker,
            "language": self._language,
            "format": "wav",
            "speed": round(float(request.speed), 2),
        }
        if self._instruct:
            payload["instruct"] = self._instruct

        timeout = httpx.Timeout(
            connect=self._connect_timeout,
            read=self._read_timeout,
            write=10.0,
            pool=5.0,
        )
        url = f"{self._base_url}/v1/tts"
        emitted = False

        try:
            async with httpx.AsyncClient(
                timeout=timeout,
                trust_env=False,
                transport=self._transport,
            ) as client:
                async with client.stream("POST", url, json=payload, headers=headers) as response:
                    if response.status_code != 200:
                        raw_err = await response.aread()
                        detail = raw_err.decode("utf-8", errors="replace").strip()[:300]
                        raise SpeechProviderError(
                            f"本地 GPU TTS 合成失败（HTTP {response.status_code}）：{detail or 'upstream error'}"
                        )
                    async for chunk in response.aiter_bytes(chunk_size=16_384):
                        if chunk:
                            emitted = True
                            yield chunk
        except SpeechProviderError:
            raise
        except httpx.TimeoutException as exc:
            raise SpeechProviderError(f"本地 GPU TTS 请求超时：{exc}") from exc
        except httpx.HTTPError as exc:
            raise SpeechProviderError(f"无法连接本地 GPU TTS 服务：{exc}") from exc

        if not emitted:
            raise SpeechEmptyAudioError("本地 GPU TTS 未返回任何音频数据")
