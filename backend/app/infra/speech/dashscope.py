from __future__ import annotations

import asyncio
import base64
import io
import json
import secrets
import string
import struct
from array import array
from collections.abc import AsyncGenerator, AsyncIterator, Callable
from contextlib import AbstractAsyncContextManager, aclosing, asynccontextmanager
from sys import byteorder
from typing import Literal, Protocol
from urllib.parse import urlsplit, urlunsplit
from uuid import uuid4
import wave

import httpx
from websockets.asyncio.client import ClientConnection, connect
from websockets.exceptions import InvalidStatus, WebSocketException

from .registry import (
    ASRModelSpec,
    TTSModelFamily,
    TTSModelSpec,
    get_asr_spec,
    get_tts_spec,
)

VoiceStatus = Literal["pending", "ready", "failed"]

_AUDIO_SAMPLE_RATE = 16_000
_AUDIO_SAMPLE_BYTES = 2
_WAV_HEADER_ALLOWANCE = 4_096
_ASR_MAX_SECONDS = 45
_ENROLL_MIN_SECONDS = 10
_ENROLL_MAX_SECONDS = 60
# Match the SDK's frame size for prerecorded files.
_PCM_CHUNK_BYTES = 12_800
_CONNECT_TIMEOUT = 10.0
_RESPONSE_TIMEOUT = 30.0
_VOICE_CREATE_IO_TIMEOUT = 45.0
_VOICE_CREATE_TOTAL_TIMEOUT = 70.0
_VOICE_RECOVERY_TIMEOUT = 8.0
_VOICE_RECOVERY_DELAYS = (0, 0.5, 1.5, 3)
_VOICE_RECOVERY_PAGE_SIZE = 10
_VOICE_PREFIX_ALPHABET = string.ascii_lowercase + string.digits
_VOICE_STATUS: dict[str, VoiceStatus] = {"DEPLOYING": "pending", "OK": "ready", "UNDEPLOYED": "failed"}
_VOICE_MISSING_CODES = {"BadRequest.ResourceNotExist", "BadRequest.VoiceNotFound"}

MAX_ASR_WAV_BYTES = _ASR_MAX_SECONDS * _AUDIO_SAMPLE_RATE * _AUDIO_SAMPLE_BYTES + _WAV_HEADER_ALLOWANCE
MAX_ENROLL_WAV_BYTES = _ENROLL_MAX_SECONDS * _AUDIO_SAMPLE_RATE * _AUDIO_SAMPLE_BYTES + _WAV_HEADER_ALLOWANCE
MAX_TTS_TEXT_CHARS = 10_000


class SpeechProviderError(Exception):
    """A provider failure whose message can be shown to the user."""


class SpeechInputError(SpeechProviderError):
    """Invalid audio, model selection, or synthesis text."""


class _VoiceEnrollmentUnconfirmed(SpeechProviderError):
    """The create request may have succeeded before the response was lost."""


def _read_pcm(audio: bytes, *, min_seconds: int, max_seconds: int) -> bytes:
    if len(audio) > max_seconds * _AUDIO_SAMPLE_RATE * _AUDIO_SAMPLE_BYTES + _WAV_HEADER_ALLOWANCE:
        raise SpeechInputError(f"音频时长不能超过 {max_seconds} 秒")
    if len(audio) < 12 or int.from_bytes(audio[4:8], "little") + 8 != len(audio):
        raise SpeechInputError("WAV 文件不完整")
    try:
        with wave.open(io.BytesIO(audio), "rb") as wav:
            if (wav.getnchannels(), wav.getsampwidth(), wav.getframerate(), wav.getcomptype()) != (
                1, _AUDIO_SAMPLE_BYTES, _AUDIO_SAMPLE_RATE, "NONE",
            ):
                raise SpeechInputError("请提供 16 kHz、单声道、16 位 PCM WAV 音频")
            frame_count = wav.getnframes()
            if not max(1, min_seconds * _AUDIO_SAMPLE_RATE) <= frame_count <= max_seconds * _AUDIO_SAMPLE_RATE:
                if min_seconds:
                    raise SpeechInputError(f"参考录音时长应为 {min_seconds} 至 {max_seconds} 秒")
                raise SpeechInputError(f"请提供一段不超过 {max_seconds} 秒的录音")
            pcm = wav.readframes(frame_count + 1)
    except (wave.Error, EOFError, struct.error):
        raise SpeechInputError("无法读取 WAV 音频") from None
    if len(pcm) != frame_count * _AUDIO_SAMPLE_BYTES:
        raise SpeechInputError("WAV 音频数据不完整")
    return pcm


def _downsample_pcm_8k(pcm: bytes) -> bytes:
    # Apply a four-tap low-pass filter before decimating by two to reduce aliasing.
    samples = array("h")
    samples.frombytes(pcm)
    if byteorder != "little":
        samples.byteswap()
    padded = [samples[0], *samples, samples[-1], samples[-1]]
    reduced = array("h", (
        (padded[i] + 3 * padded[i + 1] + 3 * padded[i + 2] + padded[i + 3]) // 8
        for i in range(0, len(samples), 2)
    ))
    if byteorder != "little":
        reduced.byteswap()
    return reduced.tobytes()


def _wav_data_uri(pcm: bytes) -> str:
    # Re-encode validated samples so ancillary WAV chunks never leave the app.
    data = io.BytesIO()
    with wave.open(data, "wb") as wav:
        wav.setparams((1, _AUDIO_SAMPLE_BYTES, _AUDIO_SAMPLE_RATE, 0, "NONE", "not compressed"))
        wav.writeframes(pcm)
    return f"data:audio/wav;base64,{base64.b64encode(data.getvalue()).decode('ascii')}"


def _provider_failure(code: object, *, status: int | None = None) -> SpeechProviderError:
    if code == "AllocationQuota.FreeTierOnly":
        return SpeechProviderError("百炼免费额度用尽或不可用，请检查当前语音模型的免费额度")
    if code == "Throttling.AllocationQuota":
        return SpeechProviderError("已达到百炼语音配额，请检查模型或音色配额")
    if code in ("Audio.AudioShortError", "Audio.AudioSilentError", "Audio.PreprocessError", "NO_VALID_AUDIO_ERROR"):
        return SpeechInputError("未检测到足够的有效语音，请在安静环境中重新录制")
    if code in ("Audio.DecoderError", "Audio.AudioRateError", "Audio.DurationLimitError"):
        return SpeechInputError("百炼无法处理这段录音，请检查格式、采样率和时长")
    if status in (401, 403) or code in ("InvalidApiKey", "AccessDenied", "Model.AccessDenied"):
        return SpeechProviderError("百炼拒绝语音请求，请检查平台密钥、模型权限和免费额度")
    if status == 429 or code in ("Throttling.RateQuota", "Throttling.RateLimit", "TooManyRequests"):
        return SpeechProviderError("百炼语音请求过多，请稍后重试")
    return SpeechProviderError("百炼未能完成语音请求，请检查模型配置或稍后重试")


def _json_object(data: str | bytes) -> dict[str, object]:
    try:
        value = json.loads(data)
    except (ValueError, UnicodeError):
        return {}
    return value if isinstance(value, dict) else {}


def _object_field(value: dict[str, object], name: str) -> dict[str, object]:
    field = value.get(name)
    return field if isinstance(field, dict) else {}


async def _send(
    socket: ClientConnection, task_id: str, action: str, payload: dict[str, object],
    *, streaming: Literal["duplex", "out"] = "duplex",
) -> None:
    await socket.send(json.dumps({
        "header": {"action": action, "task_id": task_id, "streaming": streaming},
        "payload": payload,
    }, ensure_ascii=False))


async def _receive(socket: ClientConnection, task_id: str) -> tuple[str, dict[str, object]] | bytes:
    message = await asyncio.wait_for(socket.recv(), _RESPONSE_TIMEOUT)
    if isinstance(message, bytes):
        return message
    data = _json_object(message)
    header = _object_field(data, "header")
    event = header.get("event")
    if not isinstance(event, str) or header.get("task_id", task_id) != task_id:
        raise SpeechProviderError("百炼返回了无效的语音事件")
    if event == "task-failed":
        raise _provider_failure(header.get("error_code"))
    return event, _object_field(data, "payload")


async def _start(
    socket: ClientConnection,
    task_id: str,
    *,
    task: str,
    function: str,
    model: str,
    parameters: dict[str, object],
    text: str | None = None,
) -> None:
    await _send(socket, task_id, "run-task", {
        "task_group": "audio",
        "task": task,
        "function": function,
        "model": model,
        "parameters": parameters,
        "input": {"text": text} if text is not None else {},
    }, streaming="out" if text is not None else "duplex")
    event = await _receive(socket, task_id)
    if isinstance(event, bytes) or event[0] != "task-started":
        raise SpeechProviderError("百炼语音任务启动失败")


async def _upload_pcm(socket: ClientConnection, task_id: str, pcm: bytes, chunk_size: int) -> None:
    for offset in range(0, len(pcm), chunk_size):
        await socket.send(pcm[offset:offset + chunk_size])
        # send() may finish synchronously until the buffer fills. Allow recognition events to drain.
        await asyncio.sleep(0)
    await _send(socket, task_id, "finish-task", {"input": {}})


async def _collect_transcript(socket: ClientConnection, task_id: str) -> str:
    sentences: list[str] = []
    while True:
        result = await _receive(socket, task_id)
        if isinstance(result, bytes):
            raise SpeechProviderError("百炼返回了无效的识别结果")
        event, payload = result
        if event == "task-finished":
            return " ".join(sentences)
        if event == "result-generated":
            sentence = _object_field(_object_field(payload, "output"), "sentence")
            text = sentence.get("text")
            if sentence.get("sentence_end") is True and not sentence.get("heartbeat") and isinstance(text, str):
                if cleaned := text.strip():
                    sentences.append(cleaned)


ConnectionFactory = Callable[[], AbstractAsyncContextManager[ClientConnection]]


class TTSStrategy(Protocol):
    def synthesize(
        self, spec: TTSModelSpec, voice: str | None, text: str, connect_ws: ConnectionFactory,
    ) -> AsyncGenerator[bytes, None]: ...


async def _transcribe_duplex(spec: ASRModelSpec, pcm: bytes, connect_ws: ConnectionFactory) -> str:
    task_id = str(uuid4())
    chunk_size = _PCM_CHUNK_BYTES * spec.sample_rate // _AUDIO_SAMPLE_RATE
    async with connect_ws() as socket:
        await _start(socket, task_id, task="asr", function="recognition", model=spec.name, parameters={
            "format": "pcm",
            "sample_rate": spec.sample_rate,
        })
        upload = asyncio.create_task(_upload_pcm(socket, task_id, pcm, chunk_size))
        transcript = asyncio.create_task(_collect_transcript(socket, task_id))
        try:
            async with asyncio.timeout(_ASR_MAX_SECONDS + _RESPONSE_TIMEOUT):
                _, text = await asyncio.gather(upload, transcript)
                return text
        finally:
            upload.cancel()
            transcript.cancel()
            await asyncio.gather(upload, transcript, return_exceptions=True)


async def _audio_chunks(socket: ClientConnection, task_id: str) -> AsyncIterator[bytes]:
    while True:
        result = await _receive(socket, task_id)
        if isinstance(result, bytes):
            if result:
                yield result
        elif result[0] == "task-finished":
            return


class DuplexWebSocketTTSStrategy:
    """Duplex WebSocket SpeechSynthesizer strategy shared by CosyVoice and Qwen-Audio-TTS."""

    async def synthesize(
        self, spec: TTSModelSpec, voice: str | None, text: str, connect_ws: ConnectionFactory,
    ) -> AsyncGenerator[bytes, None]:
        task_id = str(uuid4())
        async with connect_ws() as socket:
            await _start(socket, task_id, task="tts", function="SpeechSynthesizer", model=spec.name, parameters={
                "text_type": "PlainText",
                "voice": voice,
                "format": "mp3",
                "sample_rate": spec.sample_rate,
                "enable_markdown_filter": True,
            })
            await _send(socket, task_id, "continue-task", {"input": {"text": text}})
            await _send(socket, task_id, "finish-task", {"input": {}})
            async for chunk in _audio_chunks(socket, task_id):
                yield chunk


class SambertWebSocketTTSStrategy:
    """Sambert takes the whole text in run-task and streams only its output."""

    async def synthesize(
        self, spec: TTSModelSpec, voice: str | None, text: str, connect_ws: ConnectionFactory,
    ) -> AsyncGenerator[bytes, None]:
        task_id = str(uuid4())
        async with connect_ws() as socket:
            await _start(
                socket, task_id, task="tts", function="SpeechSynthesizer", model=spec.name,
                parameters={"text_type": "PlainText", "format": "mp3", "sample_rate": spec.sample_rate},
                text=text,
            )
            async for chunk in _audio_chunks(socket, task_id):
                yield chunk

_duplex_tts = DuplexWebSocketTTSStrategy()
_TTS_STRATEGIES: dict[TTSModelFamily, TTSStrategy] = {
    "cosyvoice": _duplex_tts,
    "qwen-audio-tts": _duplex_tts,
    "sambert": SambertWebSocketTTSStrategy(),
}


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
            async with connect(
                self._socket_url,
                additional_headers=self._headers,
                compression=None,
                open_timeout=_CONNECT_TIMEOUT,
                close_timeout=2.0,
            ) as socket:
                yield socket
        except InvalidStatus as exc:
            data = _json_object(bytes(exc.response.body))
            raise _provider_failure(data.get("code"), status=exc.response.status_code) from None
        except (WebSocketException, OSError, TimeoutError):
            raise SpeechProviderError("无法连接百炼语音服务或等待响应超时，请重试") from None

    async def transcribe(self, model: str, audio: bytes) -> str:
        spec = get_asr_spec(model)
        if spec is None:
            raise SpeechInputError("当前语音识别模型暂不受支持")
        pcm = _read_pcm(audio, min_seconds=0, max_seconds=_ASR_MAX_SECONDS)
        if spec.protocol != "duplex":
            return await self._transcribe_http(spec, pcm)
        if spec.sample_rate == 8_000:
            pcm = _downsample_pcm_8k(pcm)
        return await _transcribe_duplex(spec, pcm, self._connection)

    async def _transcribe_http(self, spec: ASRModelSpec, pcm: bytes) -> str:
        messages = [{"role": "user", "content": [
            {"type": "input_audio", "input_audio": {"data": _wav_data_uri(pcm)}},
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
            async with asyncio.timeout(_RESPONSE_TIMEOUT):
                async with httpx.AsyncClient(timeout=httpx.Timeout(_RESPONSE_TIMEOUT, connect=_CONNECT_TIMEOUT)) as client:
                    response = await client.post(url, headers=self._headers, json=body)
        except (httpx.RequestError, TimeoutError):
            raise SpeechProviderError("无法连接百炼识别服务或等待响应超时，请重试") from None
        result = _json_object(response.content)
        code = result.get("code") or _object_field(result, "error").get("code")
        if not response.is_success or code:
            raise _provider_failure(code, status=response.status_code)
        if compatible:
            choices = result.get("choices")
            first = choices[0] if isinstance(choices, list) and choices else None
            text = _object_field(first, "message").get("content") if isinstance(first, dict) else None
        else:
            text = _object_field(result, "output").get("text")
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
        io_timeout = _VOICE_CREATE_IO_TIMEOUT if creating else _RESPONSE_TIMEOUT
        try:
            async with asyncio.timeout(_VOICE_CREATE_TOTAL_TIMEOUT if creating else None):
                async with httpx.AsyncClient(timeout=httpx.Timeout(io_timeout, connect=_CONNECT_TIMEOUT)) as client:
                    response = await client.post(self._voice_url, headers=self._headers, json={
                        "model": "voice-enrollment", "input": request,
                    })
        except (
            httpx.ReadTimeout, httpx.WriteTimeout, httpx.ReadError, httpx.WriteError,
            httpx.CloseError, httpx.RemoteProtocolError, TimeoutError,
        ):
            if creating:
                raise _VoiceEnrollmentUnconfirmed from None
            raise SpeechProviderError("无法连接百炼音色服务或等待响应超时，请重试") from None
        except httpx.RequestError:
            raise SpeechProviderError("无法连接百炼音色服务或等待响应超时，请重试") from None
        data = _json_object(response.content)
        code = data.get("code")
        if ignore_missing and isinstance(code, str) and code in _VOICE_MISSING_CODES:
            return None
        if creating and (response.status_code == 408 or response.is_server_error):
            raise _VoiceEnrollmentUnconfirmed
        if not response.is_success or code:
            raise _provider_failure(code, status=response.status_code)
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
        pcm = _read_pcm(audio, min_seconds=_ENROLL_MIN_SECONDS, max_seconds=_ENROLL_MAX_SECONDS)
        prefix = "v" + "".join(secrets.choice(_VOICE_PREFIX_ALPHABET) for _ in range(9))
        try:
            output = await self._post_voice({
                "action": "create_voice",
                "target_model": model,
                "prefix": prefix,
                "audio": _wav_data_uri(pcm),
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

    async def synthesize(self, model: str, voice: str | None, text: str) -> AsyncGenerator[bytes, None]:
        spec = get_tts_spec(model)
        if spec is None:
            raise SpeechInputError("当前语音合成模型暂不受支持")
        if (voice is None) != (spec.system_preview is not None):
            raise SpeechInputError("音色类型与语音合成模型不匹配")
        if not text.strip() or len(text) > MAX_TTS_TEXT_CHARS:
            raise SpeechInputError(f"请提供一段不超过 {MAX_TTS_TEXT_CHARS} 字的回复用于朗读")
        stream = _TTS_STRATEGIES[spec.family].synthesize(spec, voice, text, self._connection)
        async with aclosing(stream):
            async for chunk in stream:
                yield chunk
