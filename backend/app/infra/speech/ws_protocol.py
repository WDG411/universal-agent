# DashScope 语音 WebSocket 帧协议与 TTS 合成策略（CosyVoice / Qwen-Audio-TTS / Sambert）。

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, AsyncIterator, Callable
from contextlib import AbstractAsyncContextManager
import json
from typing import Literal, Protocol
from uuid import uuid4

from websockets.asyncio.client import ClientConnection

from .audio_codec import ASR_MAX_SECONDS, AUDIO_SAMPLE_RATE, SpeechInputError, SpeechProviderError
from .registry import ASRModelSpec, TTSModelFamily, TTSModelSpec

# Match the SDK's frame size for prerecorded files.
PCM_CHUNK_BYTES = 12_800
RESPONSE_TIMEOUT = 30.0

ConnectionFactory = Callable[[], AbstractAsyncContextManager[ClientConnection]]


def provider_failure(code: object, *, status: int | None = None) -> SpeechProviderError:
    """将百炼上游错误码与 HTTP 状态映射为面向用户的安全提示。"""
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


def json_object(data: str | bytes) -> dict[str, object]:
    try:
        value = json.loads(data)
    except (ValueError, UnicodeError):
        return {}
    return value if isinstance(value, dict) else {}


def object_field(value: dict[str, object], name: str) -> dict[str, object]:
    field = value.get(name)
    return field if isinstance(field, dict) else {}


async def _send(
    socket: ClientConnection,
    task_id: str,
    action: str,
    payload: dict[str, object],
    *,
    streaming: Literal["duplex", "out"] = "duplex",
) -> None:
    await socket.send(json.dumps({
        "header": {"action": action, "task_id": task_id, "streaming": streaming},
        "payload": payload,
    }, ensure_ascii=False))


async def _receive(socket: ClientConnection, task_id: str) -> tuple[str, dict[str, object]] | bytes:
    message = await asyncio.wait_for(socket.recv(), RESPONSE_TIMEOUT)
    if isinstance(message, bytes):
        return message
    data = json_object(message)
    header = object_field(data, "header")
    event = header.get("event")
    if not isinstance(event, str) or header.get("task_id", task_id) != task_id:
        raise SpeechProviderError("百炼返回了无效的语音事件")
    if event == "task-failed":
        raise provider_failure(header.get("error_code"))
    return event, object_field(data, "payload")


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
            sentence = object_field(object_field(payload, "output"), "sentence")
            text = sentence.get("text")
            if sentence.get("sentence_end") is True and not sentence.get("heartbeat") and isinstance(text, str):
                if cleaned := text.strip():
                    sentences.append(cleaned)


async def transcribe_duplex(spec: ASRModelSpec, pcm: bytes, connect_ws: ConnectionFactory) -> str:
    """通过双工 WebSocket 上传 PCM 音频并聚合最终句段转写结果。"""
    task_id = str(uuid4())
    chunk_size = PCM_CHUNK_BYTES * spec.sample_rate // AUDIO_SAMPLE_RATE
    async with connect_ws() as socket:
        await _start(socket, task_id, task="asr", function="recognition", model=spec.name, parameters={
            "format": "pcm",
            "sample_rate": spec.sample_rate,
        })
        upload = asyncio.create_task(_upload_pcm(socket, task_id, pcm, chunk_size))
        transcript = asyncio.create_task(_collect_transcript(socket, task_id))
        try:
            async with asyncio.timeout(ASR_MAX_SECONDS + RESPONSE_TIMEOUT):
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


def _clamp_dashscope_rate(speed: float) -> float:
    """将应用层语速倍率夹紧至百炼 TTS 支持的 [0.5, 2.0] 区间。"""
    return round(max(0.5, min(2.0, float(speed))), 2)


class TTSStrategy(Protocol):
    def synthesize(
        self, spec: TTSModelSpec, voice: str | None, text: str, connect_ws: ConnectionFactory,
        *, speed: float = 1.0,
    ) -> AsyncGenerator[bytes, None]: ...


class DuplexWebSocketTTSStrategy:
    """Duplex WebSocket SpeechSynthesizer strategy shared by CosyVoice and Qwen-Audio-TTS."""

    async def synthesize(
        self, spec: TTSModelSpec, voice: str | None, text: str, connect_ws: ConnectionFactory,
        *, speed: float = 1.0,
    ) -> AsyncGenerator[bytes, None]:
        task_id = str(uuid4())
        async with connect_ws() as socket:
            await _start(socket, task_id, task="tts", function="SpeechSynthesizer", model=spec.name, parameters={
                "text_type": "PlainText",
                "voice": voice,
                "format": "mp3",
                "sample_rate": spec.sample_rate,
                "rate": _clamp_dashscope_rate(speed),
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
        *, speed: float = 1.0,
    ) -> AsyncGenerator[bytes, None]:
        task_id = str(uuid4())
        async with connect_ws() as socket:
            await _start(
                socket, task_id, task="tts", function="SpeechSynthesizer", model=spec.name,
                parameters={
                    "text_type": "PlainText",
                    "format": "mp3",
                    "sample_rate": spec.sample_rate,
                    "rate": _clamp_dashscope_rate(speed),
                },
                text=text,
            )
            async for chunk in _audio_chunks(socket, task_id):
                yield chunk


_duplex_tts = DuplexWebSocketTTSStrategy()
TTS_STRATEGIES: dict[TTSModelFamily, TTSStrategy] = {
    "cosyvoice": _duplex_tts,
    "qwen-audio-tts": _duplex_tts,
    "sambert": SambertWebSocketTTSStrategy(),
}
