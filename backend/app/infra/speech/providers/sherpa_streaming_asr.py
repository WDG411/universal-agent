"""本地 CPU 真流式语音识别（sherpa-onnx Streaming Zipformer）：

直接消费 LiveKit WebRTC 上行 16kHz PCM16 帧，边说边解码（单帧 < 5ms，零 GPU 显存占用），
话音落下后调用 `finish()` 仅需 30~80ms 即可吐出最终文本，彻底消除离线整段 ASR 的串行等待。
"""

from __future__ import annotations

import asyncio
from pathlib import Path
import threading
from typing import Any

import numpy as np

from app.core.logging import get_logger

from ..audio_codec import SpeechInputError, SpeechProviderError
from .sherpa_onnx import _decode_wav_mono_float32

logger = get_logger(__name__)

LOCAL_ASR_STREAMING_ZIPFORMER_ID = "local:sherpa-streaming-zipformer"
LOCAL_ASR_STREAMING_ZIPFORMER_LABEL = "Zipformer 流式（CPU 极速）"

_STREAMING_SAMPLE_RATE = 16_000
_TAIL_SILENCE_SECONDS = 0.30

_recognizer_cache_lock = threading.Lock()
_recognizer_load_lock = threading.Lock()
_cached_recognizer: tuple[str, Any] | None = None


def _pick_onnx(model_dir: Path, prefix: str) -> Path | None:
    int8_matches = sorted(
        p for p in model_dir.glob(f"{prefix}*.int8.onnx") if p.is_file()
    )
    if int8_matches:
        return int8_matches[0]
    fp32_matches = sorted(
        p for p in model_dir.glob(f"{prefix}*.onnx") if p.is_file() and ".int8." not in p.name
    )
    if fp32_matches:
        return fp32_matches[0]
    return None


def find_streaming_zipformer_files(model_dir: Path) -> tuple[Path, Path, Path, Path] | None:
    """在目录中定位 Streaming Zipformer 所需的 encoder / decoder / joiner / tokens 资产。"""
    if not model_dir.is_dir():
        return None
    encoder = _pick_onnx(model_dir, "encoder")
    decoder = _pick_onnx(model_dir, "decoder")
    joiner = _pick_onnx(model_dir, "joiner")
    tokens = model_dir / "tokens.txt"
    if encoder is None or decoder is None or joiner is None or not tokens.is_file():
        return None
    return encoder, decoder, joiner, tokens


def is_streaming_zipformer_ready(model_dir: Path) -> bool:
    return find_streaming_zipformer_files(model_dir) is not None


def _load_streaming_recognizer(model_dir: Path, num_threads: int = 2) -> Any:
    global _cached_recognizer
    cache_key = f"{model_dir.resolve()}:{num_threads}"
    with _recognizer_cache_lock:
        if _cached_recognizer is not None and _cached_recognizer[0] == cache_key:
            return _cached_recognizer[1]

    with _recognizer_load_lock:
        with _recognizer_cache_lock:
            if _cached_recognizer is not None and _cached_recognizer[0] == cache_key:
                return _cached_recognizer[1]

        files = find_streaming_zipformer_files(model_dir)
        if files is None:
            raise SpeechProviderError(f"流式 Zipformer 语音识别模型尚未就绪：{model_dir}")
        encoder, decoder, joiner, tokens = files

        try:
            import sherpa_onnx
        except ImportError as exc:
            raise SpeechProviderError("后端尚未安装 sherpa-onnx，无法启用流式语音识别") from exc

        recognizer = sherpa_onnx.OnlineRecognizer.from_transducer(
            tokens=str(tokens),
            encoder=str(encoder),
            decoder=str(decoder),
            joiner=str(joiner),
            num_threads=max(1, num_threads),
            sample_rate=_STREAMING_SAMPLE_RATE,
            feature_dim=80,
            decoding_method="greedy_search",
            enable_endpoint_detection=False,
            provider="cpu",
        )
        with _recognizer_cache_lock:
            _cached_recognizer = (cache_key, recognizer)
        logger.info(
            "已加载本地 CPU 流式 Zipformer ASR 模型",
            encoder=encoder.name,
            num_threads=num_threads,
        )
        return recognizer


class StreamingZipformerSession:
    """单轮流式语音识别会话：支持增量喂入 16kHz PCM16 帧并实时解码。"""

    def __init__(self, recognizer: Any, *, sample_rate: int = _STREAMING_SAMPLE_RATE) -> None:
        self._recognizer = recognizer
        self._sample_rate = sample_rate
        self._stream: Any = None
        self._lock = threading.Lock()
        self._has_audio = False

    def _ensure_stream(self) -> Any:
        if self._stream is None:
            self._stream = self._recognizer.create_stream()
        return self._stream

    def feed_pcm16(self, pcm16_bytes: bytes, *, sample_rate: int | None = None) -> str:
        """同步喂入 16kHz 单声道 PCM16 原始字节并增量解码，返回当前已识别的部分文本。"""
        sample_count = len(pcm16_bytes) // 2
        if sample_count <= 0:
            return ""
        sr = sample_rate or self._sample_rate
        samples = np.ascontiguousarray(
            np.frombuffer(pcm16_bytes[: sample_count * 2], dtype="<i2").astype(np.float32) / 32768.0,
            dtype=np.float32,
        )
        with self._lock:
            stream = self._ensure_stream()
            stream.accept_waveform(sr, samples)
            self._has_audio = True
            while self._recognizer.is_ready(stream):
                self._recognizer.decode_stream(stream)
            return str(self._recognizer.get_result(stream) or "").strip()

    def finish(self, *, sample_rate: int | None = None) -> str:
        """补尾静音冲刷剩余帧并提取本轮最终转写文本，随后重置流状态。"""
        sr = sample_rate or self._sample_rate
        with self._lock:
            stream = self._stream
            has_audio = self._has_audio
            self._stream = None
            self._has_audio = False
            if stream is None or not has_audio:
                return ""
            tail_silence = np.zeros(int(sr * _TAIL_SILENCE_SECONDS), dtype=np.float32)
            stream.accept_waveform(sr, tail_silence)
            stream.input_finished()
            while self._recognizer.is_ready(stream):
                self._recognizer.decode_stream(stream)
            return str(self._recognizer.get_result(stream) or "").strip()

    def reset(self) -> None:
        """打断或取消时立即丢弃当前在途解码流。"""
        with self._lock:
            self._stream = None
            self._has_audio = False


def open_streaming_zipformer_session(
    model_dir: Path,
    *,
    num_threads: int = 2,
) -> StreamingZipformerSession | None:
    """若本地流式 Zipformer 模型已就绪则返回流式会话，否则返回 None。"""
    if not is_streaming_zipformer_ready(model_dir):
        return None
    recognizer = _load_streaming_recognizer(model_dir, num_threads=num_threads)
    return StreamingZipformerSession(recognizer)


async def warmup_streaming_asr_model(model_dir: Path, *, num_threads: int = 2) -> bool:
    """应用启动时后台预热流式 Zipformer，避免首轮语音通话产生模型加载冷启动延迟。"""
    if not is_streaming_zipformer_ready(model_dir):
        logger.info("未检测到流式 Zipformer 模型目录，跳过预热", model_dir=str(model_dir))
        return False
    try:
        await asyncio.to_thread(_load_streaming_recognizer, model_dir, num_threads)
        return True
    except Exception as exc:  # noqa: BLE001
        logger.warning("流式 Zipformer 模型后台预热失败", model_dir=str(model_dir), reason=str(exc))
        return False


async def transcribe_streaming_zipformer_wav(
    model_dir: Path,
    audio_bytes: bytes,
    *,
    num_threads: int = 2,
) -> str:
    """兼容单次 WAV 文件转写接口（供 REST /transcribe 或离线回退使用）。"""
    if not audio_bytes:
        raise SpeechInputError("音频内容为空")

    def _run() -> str:
        samples, sample_rate = _decode_wav_mono_float32(audio_bytes)
        recognizer = _load_streaming_recognizer(model_dir, num_threads=num_threads)
        stream = recognizer.create_stream()
        stream.accept_waveform(sample_rate, samples)
        tail = np.zeros(int(sample_rate * _TAIL_SILENCE_SECONDS), dtype=np.float32)
        stream.accept_waveform(sample_rate, tail)
        stream.input_finished()
        while recognizer.is_ready(stream):
            recognizer.decode_stream(stream)
        return str(recognizer.get_result(stream) or "").strip()

    return await asyncio.to_thread(_run)


__all__ = [
    "LOCAL_ASR_STREAMING_ZIPFORMER_ID",
    "LOCAL_ASR_STREAMING_ZIPFORMER_LABEL",
    "StreamingZipformerSession",
    "find_streaming_zipformer_files",
    "is_streaming_zipformer_ready",
    "open_streaming_zipformer_session",
    "transcribe_streaming_zipformer_wav",
    "warmup_streaming_asr_model",
]
