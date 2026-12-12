"""本地独立 GPU ASR（Qwen3-ASR-0.6B HTTP 服务）语音转写适配器。"""

from __future__ import annotations

import httpx

from ..audio_codec import SpeechInputError, SpeechProviderError
from ..http_client import EndpointCircuitBreaker, LocalSpeechHttpClient

LOCAL_ASR_QWEN3_ID = "local:qwen3-asr:0.6b"
LOCAL_ASR_QWEN3_LABEL = "Qwen3-ASR-0.6B（GPU）"


class LocalQwenAsrAdapter:
    """对接独立本地 GPU Qwen3-ASR HTTP 服务（POST /v1/asr）的语音转写适配器。"""

    def __init__(
        self,
        *,
        base_url: str,
        api_token: str = "",
        connect_timeout: float = 3.0,
        read_timeout: float = 30.0,
        transport: httpx.AsyncBaseTransport | None = None,
        circuit_breaker: EndpointCircuitBreaker | None = None,
    ) -> None:
        self._http = LocalSpeechHttpClient(
            base_url=base_url,
            service_name="本地 GPU ASR",
            unconfigured_message="未配置本地 GPU ASR 服务地址（LOCAL_ASR_URL）",
            api_token=api_token,
            connect_timeout=connect_timeout,
            read_timeout=read_timeout,
            transport=transport,
            circuit_breaker=circuit_breaker,
        )

    @property
    def name(self) -> str:
        return LOCAL_ASR_QWEN3_ID

    def is_available(self) -> bool:
        return self._http.is_available()

    async def transcribe(self, audio: bytes, *, language: str | None = None) -> str:
        if not self._http.base_url:
            raise SpeechProviderError("未配置本地 GPU ASR 服务地址（LOCAL_ASR_URL）")
        if not audio:
            raise SpeechInputError("音频内容为空")

        files = {"file": ("audio.wav", audio, "audio/wav")}
        data = {"language": language.strip()} if language and language.strip() else None

        payload = await self._http.post_json(
            "/v1/asr",
            files=files,
            data=data,
            error_prefix="本地 GPU ASR 识别失败",
        )
        if "text" not in payload:
            raise SpeechProviderError("本地 GPU ASR 响应缺少 text 字段")

        return str(payload.get("text") or "").strip()


async def transcribe_local_qwen_asr(
    base_url: str,
    audio: bytes,
    *,
    api_token: str = "",
    connect_timeout: float = 3.0,
    read_timeout: float = 30.0,
    language: str | None = None,
    transport: httpx.AsyncBaseTransport | None = None,
) -> str:
    adapter = LocalQwenAsrAdapter(
        base_url=base_url,
        api_token=api_token,
        connect_timeout=connect_timeout,
        read_timeout=read_timeout,
        transport=transport,
    )
    return await adapter.transcribe(audio, language=language)
