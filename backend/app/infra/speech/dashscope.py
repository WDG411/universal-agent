# 百炼语音门面（Facade）：协调 HTTP ASR、音色复刻生命周期与 WebSocket 双工流式转写/合成。

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, AsyncIterator
from contextlib import aclosing, asynccontextmanager
import secrets
import string
from typing import Literal
from urllib.parse import urlsplit, urlunsplit

import httpx
from websockets.asyncio.client import ClientConnection, connect
from websockets.exceptions import InvalidStatus, WebSocketException

from app.core.outbound_guard import create_safe_async_client, validate_outbound_url

from .audio_codec import (
    ASR_MAX_SECONDS,
    ENROLL_MAX_SECONDS,
    ENROLL_MIN_SECONDS,
    MAX_ASR_WAV_BYTES,
    MAX_ENROLL_WAV_BYTES,
    SpeechInputError,
    SpeechProviderError,
    downsample_pcm_8k,
    read_pcm,
    wav_data_uri,
)
from .registry import ASRModelSpec, get_asr_spec, get_tts_spec
from .ws_protocol import (
    RESPONSE_TIMEOUT,
    TTS_STRATEGIES,
    json_object,
    object_field,
    provider_failure,
    transcribe_duplex,
)

VoiceStatus = Literal["pending", "ready", "failed"]

_CONNECT_TIMEOUT = 10.0
_VOICE_CREATE_IO_TIMEOUT = 45.0
_VOICE_CREATE_TOTAL_TIMEOUT = 70.0
_VOICE_RECOVERY_TIMEOUT = 8.0
_VOICE_RECOVERY_DELAYS = (0, 0.5, 1.5, 3)
_VOICE_RECOVERY_PAGE_SIZE = 10
_VOICE_PREFIX_ALPHABET = string.ascii_lowercase + string.digits
_VOICE_STATUS: dict[str, VoiceStatus] = {"DEPLOYING": "pending", "OK": "ready", "UNDEPLOYED": "failed"}
_VOICE_MISSING_CODES = {"BadRequest.ResourceNotExist", "BadRequest.VoiceNotFound"}

MAX_TTS_TEXT_CHARS = 10_000

__all__ = [
    "MAX_ASR_WAV_BYTES",
    "MAX_ENROLL_WAV_BYTES",
    "MAX_TTS_TEXT_CHARS",
    "DashScopeSpeech",
    "SpeechInputError",
    "SpeechProviderError",
    "VoiceStatus",
]


class _VoiceEnrollmentUnconfirmed(SpeechProviderError):
    """The create request may have succeeded before the response was lost."""


class DashScopeSpeech:
    """Facade for DashScope ASR, TTS synthesis, and voice-enrollment endpoints."""

    def __init__(self, *, base_url: str, api_key: str) -> None:
        try:
            url = urlsplit(base_url.strip() or "https://dashscope.aliyuncs.com")
            port = url.port
        except ValueError:
            raise SpeechProviderError("百炼平台的服务地址无效") from None
        if (
            url.scheme not in ("https", "http") or not url.hostname or port == 0
            or url.username is not None or url.query or url.fragment
        ):
            raise SpeechProviderError("百炼平台的服务地址无效")
        if not api_key.strip():
            raise SpeechProviderError("请配置百炼平台的 API Key")
        root_path = url.path.rstrip("/").removesuffix("/compatible-mode/v1").removesuffix("/api/v1")
        self._http_root = urlunsplit((url.scheme, url.netloc, root_path, "", ""))
        self._voice_url = f"{self._http_root}/api/v1/services/audio/tts/customization"
        ws_scheme = "wss" if url.scheme == "https" else "ws"
        self._socket_url = urlunsplit((ws_scheme, url.netloc, f"{root_path}/api-ws/v1/inference", "", ""))
        self._headers = {"Authorization": f"Bearer {api_key.strip()}"}

    @asynccontextmanager
    async def _connection(self) -> AsyncIterator[ClientConnection]:
        try:
            validate_outbound_url(self._http_root)
        except ValueError:
            raise SpeechProviderError("百炼平台的服务地址被安全策略拦截") from None
        try:
            async with connect(
                self._socket_url,
                additional_headers=self._headers,
                compression=None,
                open_timeout=_CONNECT_TIMEOUT,
                close_timeout=2.0,
            ) as socket:
                yield socket
        except InvalidStatus as exc:
            data = json_object(bytes(exc.response.body))
            raise provider_failure(data.get("code"), status=exc.response.status_code) from None
        except (WebSocketException, OSError, TimeoutError):
            raise SpeechProviderError("无法连接百炼语音服务或等待响应超时，请重试") from None

    async def transcribe(self, model: str, audio: bytes) -> str:
        spec = get_asr_spec(model)
        if spec is None:
            raise SpeechInputError("当前语音识别模型暂不受支持")
        pcm = read_pcm(audio, min_seconds=0, max_seconds=ASR_MAX_SECONDS)
        if spec.protocol != "duplex":
            return await self._transcribe_http(spec, pcm)
        if spec.sample_rate == 8_000:
            pcm = downsample_pcm_8k(pcm)
        return await transcribe_duplex(spec, pcm, self._connection)

    async def _transcribe_http(self, spec: ASRModelSpec, pcm: bytes) -> str:
        messages = [{"role": "user", "content": [
            {"type": "input_audio", "input_audio": {"data": wav_data_uri(pcm)}},
        ]}]
        compatible = spec.protocol == "compatible-http"
        body: dict[str, object] = {"model": spec.name}
        if compatible:
            url = f"{self._http_root}/compatible-mode/v1/chat/completions"
            body.update(messages=messages, stream=False)
        else:
            url = f"{self._http_root}/api/v1/services/aigc/multimodal-generation/generation"
            body.update(input={"messages": messages}, parameters={"format": "wav", "sample_rate": "16000"})

        try:
            async with asyncio.timeout(RESPONSE_TIMEOUT):
                async with create_safe_async_client(timeout=httpx.Timeout(RESPONSE_TIMEOUT, connect=_CONNECT_TIMEOUT)) as client:
                    response = await client.post(url, headers=self._headers, json=body)
        except ValueError:
            raise SpeechProviderError("百炼平台的服务地址被安全策略拦截") from None
        except (httpx.RequestError, TimeoutError):
            raise SpeechProviderError("无法连接百炼识别服务或等待响应超时，请重试") from None
        result = json_object(response.content)
        code = result.get("code") or object_field(result, "error").get("code")
        if not response.is_success or code:
            raise provider_failure(code, status=response.status_code)
        if compatible:
            choices = result.get("choices")
            first = choices[0] if isinstance(choices, list) and choices else None
            text = object_field(first, "message").get("content") if isinstance(first, dict) else None
        else:
            text = object_field(result, "output").get("text")
        if not isinstance(text, str):
            raise SpeechProviderError("百炼返回了无效的识别结果")
        return text.strip()

    async def _post_voice(
        self,
        request: dict[str, object],
        *,
        ignore_missing: bool = False,
    ) -> dict[str, object] | None:
        creating = request.get("action") == "create_voice"
        io_timeout = _VOICE_CREATE_IO_TIMEOUT if creating else RESPONSE_TIMEOUT
        try:
            async with asyncio.timeout(_VOICE_CREATE_TOTAL_TIMEOUT if creating else None):
                async with create_safe_async_client(timeout=httpx.Timeout(io_timeout, connect=_CONNECT_TIMEOUT)) as client:
                    response = await client.post(self._voice_url, headers=self._headers, json={
                        "model": "voice-enrollment", "input": request,
                    })
        except ValueError:
            raise SpeechProviderError("百炼平台的服务地址被安全策略拦截") from None
        except (
            httpx.ReadTimeout, httpx.WriteTimeout, httpx.ReadError, httpx.WriteError,
            httpx.CloseError, httpx.RemoteProtocolError, TimeoutError,
        ):
            if creating:
                raise _VoiceEnrollmentUnconfirmed from None
            raise SpeechProviderError("无法连接百炼音色服务或等待响应超时，请重试") from None
        except httpx.RequestError:
            raise SpeechProviderError("无法连接百炼音色服务或等待响应超时，请重试") from None
        data = json_object(response.content)
        code = data.get("code")
        if ignore_missing and isinstance(code, str) and code in _VOICE_MISSING_CODES:
            return None
        if creating and (response.status_code == 408 or response.is_server_error):
            raise _VoiceEnrollmentUnconfirmed
        if not response.is_success or code:
            raise provider_failure(code, status=response.status_code)
        output = data.get("output")
        if not isinstance(output, dict):
            if creating:
                raise _VoiceEnrollmentUnconfirmed
            raise SpeechProviderError("百炼返回了无效的音色信息")
        return output

    async def _recover_enrollment(self, model: str, prefix: str) -> str | None:
        expected_id_prefix = f"{model}-{prefix}-"
        try:
            async with asyncio.timeout(_VOICE_RECOVERY_TIMEOUT):
                for delay in _VOICE_RECOVERY_DELAYS:
                    if delay:
                        await asyncio.sleep(delay)
                    try:
                        output = await self._post_voice({
                            "action": "list_voice", "prefix": prefix,
                            "page_size": _VOICE_RECOVERY_PAGE_SIZE, "page_index": 0,
                        })
                        rows = output.get("voice_list") if output is not None else None
                        if not isinstance(rows, list):
                            continue
                        if len(rows) >= _VOICE_RECOVERY_PAGE_SIZE:
                            return None
                        matches = {
                            voice_id for row in rows
                            if isinstance(row, dict) and row.get("target_model") == model
                            and isinstance(voice_id := row.get("voice_id"), str)
                            and voice_id.startswith(expected_id_prefix) and len(voice_id) > len(expected_id_prefix)
                        }
                        if len(matches) > 1:
                            return None
                        if matches:
                            voice_id = matches.pop()
                            detail = await self._post_voice({"action": "query_voice", "voice_id": voice_id}, ignore_missing=True)
                            if detail is not None and detail.get("target_model") == model:
                                return voice_id
                    except SpeechProviderError:
                        continue
        except TimeoutError:
            return None
        return None

    async def enroll(self, model: str, audio: bytes) -> str:
        spec = get_tts_spec(model)
        if spec is None or spec.system_preview is not None:
            raise SpeechInputError("当前语音合成模型暂不支持音色复刻")
        pcm = read_pcm(audio, min_seconds=ENROLL_MIN_SECONDS, max_seconds=ENROLL_MAX_SECONDS)
        prefix = "v" + "".join(secrets.choice(_VOICE_PREFIX_ALPHABET) for _ in range(9))
        try:
            output = await self._post_voice({
                "action": "create_voice",
                "target_model": model,
                "prefix": prefix,
                "audio": wav_data_uri(pcm),
            })
            voice = output.get("voice_id") if output is not None else None
            if isinstance(voice, str) and voice:
                return voice
        except _VoiceEnrollmentUnconfirmed:
            pass
        # A lost response does not justify sending a second creation request.
        recovered = await self._recover_enrollment(model, prefix)
        if recovered is not None:
            return recovered
        raise SpeechProviderError("百炼暂未确认音色创建结果，请先查看百炼音色列表，再决定是否重试")

    async def voice_status(self, voice: str) -> VoiceStatus:
        output = await self._post_voice({"action": "query_voice", "voice_id": voice}, ignore_missing=True)
        if output is None:
            return "failed"
        status = output.get("status")
        if not isinstance(status, str) or status not in _VOICE_STATUS:
            raise SpeechProviderError("百炼返回了未知的音色状态")
        return _VOICE_STATUS[status]

    async def delete_voice(self, voice: str) -> None:
        await self._post_voice({"action": "delete_voice", "voice_id": voice}, ignore_missing=True)

    async def synthesize(
        self, model: str, voice: str | None, text: str, *, speed: float = 1.0,
    ) -> AsyncGenerator[bytes, None]:
        spec = get_tts_spec(model)
        if spec is None:
            raise SpeechInputError("当前语音合成模型暂不受支持")
        if (voice is None) != (spec.system_preview is not None):
            raise SpeechInputError("音色类型与语音合成模型不匹配")
        if not text.strip() or len(text) > MAX_TTS_TEXT_CHARS:
            raise SpeechInputError(f"请提供一段不超过 {MAX_TTS_TEXT_CHARS} 字的回复用于朗读")
        stream = TTS_STRATEGIES[spec.family].synthesize(spec, voice, text, self._connection, speed=speed)
        async with aclosing(stream):
            async for chunk in stream:
                yield chunk
