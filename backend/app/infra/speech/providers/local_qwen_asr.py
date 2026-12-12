"""本地独立 GPU ASR（Qwen3-ASR-0.6B HTTP 服务）语音转写适配器。"""

from __future__ import annotations

import httpx

from ..audio_codec import SpeechInputError, SpeechProviderError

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
    ) -> None:
        self._base_url = base_url.strip().rstrip("/")
        self._api_token = api_token.strip()
        self._connect_timeout = connect_timeout
        self._read_timeout = read_timeout
        self._transport = transport

    def is_available(self) -> bool:
        return bool(self._base_url)

    async def transcribe(self, audio: bytes, *, language: str | None = None) -> str:
        if not self._base_url:
            raise SpeechProviderError("未配置本地 GPU ASR 服务地址（LOCAL_ASR_URL）")
        if not audio:
            raise SpeechInputError("音频内容为空")

        headers: dict[str, str] = {}
        if self._api_token:
            headers["Authorization"] = f"Bearer {self._api_token}"

        files = {"file": ("audio.wav", audio, "audio/wav")}
        data = {"language": language.strip()} if language and language.strip() else None

        timeout = httpx.Timeout(
            connect=self._connect_timeout,
            read=self._read_timeout,
            write=10.0,
            pool=5.0,
        )
        url = f"{self._base_url}/v1/asr"

        try:
            async with httpx.AsyncClient(
                timeout=timeout,
                trust_env=False,
                transport=self._transport,
            ) as client:
                response = await client.post(url, files=files, data=data, headers=headers)
        except httpx.TimeoutException as exc:
            raise SpeechProviderError(f"本地 GPU ASR 请求超时：{exc}") from exc
        except httpx.HTTPError as exc:
            raise SpeechProviderError(f"无法连接本地 GPU ASR 服务：{exc}") from exc

        if response.status_code != 200:
            detail = response.text.strip()[:300]
            raise SpeechProviderError(
                f"本地 GPU ASR 识别失败（HTTP {response.status_code}）：{detail or 'upstream error'}"
            )

        try:
            payload = response.json()
        except ValueError as exc:
            raise SpeechProviderError("本地 GPU ASR 返回格式异常") from exc

        if not isinstance(payload, dict) or "text" not in payload:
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
