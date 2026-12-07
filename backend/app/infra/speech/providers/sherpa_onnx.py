"""本地 sherpa-onnx 离线语音识别（SenseVoiceSmall）与语音合成（Piper ONNX）适配器。

并发与锁设计：
- 模型加载采用「缓存快路径 + per-key singleflight 锁」，重初始化不占用全局缓存字典锁；
- CPU 推理通过有界信号量（BoundedSemaphore）限制并发数，避免高并发语音请求打满线程或竞争底层推理实例。
"""

from __future__ import annotations

import asyncio
from collections import OrderedDict
from collections.abc import AsyncGenerator, Callable
import io
from pathlib import Path
import shutil
import threading
import wave

from app.core.logging import get_logger

from ..archive_manager import (
    _offline_tts_manager,
    _sensevoice_manager,
    is_offline_tts_ready,
    is_sensevoice_ready,
)
from ..audio_codec import SpeechInputError, SpeechProviderError
from ..onnx_package import find_onnx_voice_assets
from .base import TtsRequest

logger = get_logger(__name__)

LOCAL_ASR_SENSEVOICE_ID = "local:sensevoice-small"
LOCAL_ASR_SENSEVOICE_LABEL = "SenseVoiceSmall"
LOCAL_ONNX_TTS_MODEL_ID = "local:sherpa-onnx"
LOCAL_OFFLINE_TTS_HUAYAN_ID = "local:sherpa-onnx:zh_CN-huayan-medium"
LOCAL_OFFLINE_TTS_HUAYAN_LABEL = "华研"
LOCAL_OFFLINE_TTS_PREVIEW = "你好，我是你的语音助手，你可以直接跟我说话。"

_TTS_CACHE_MAX = 4
_tts_cache_lock = threading.Lock()
_tts_cache: OrderedDict[tuple[str, int], object] = OrderedDict()
_tts_key_locks: dict[tuple[str, int], threading.Lock] = {}
_tts_inference_sem = threading.BoundedSemaphore(2)

_asr_cache_lock = threading.Lock()
_asr_load_lock = threading.Lock()
_asr_recognizer: tuple[str, object] | None = None
_asr_inference_sem = threading.BoundedSemaphore(2)


def is_local_onnx_voice(model_id: str) -> bool:
    return model_id == LOCAL_ONNX_TTS_MODEL_ID


def _decode_wav_mono_float32(audio_bytes: bytes) -> tuple[list[float], int]:
    """将客户端上传的 WAV 字节解码为单声道 float32 采样列表与采样率。"""
    try:
        import numpy as np
    except ImportError as exc:  # pragma: no cover
        raise SpeechProviderError("后端缺少 numpy 依赖，无法解码本地音频") from exc

    try:
        with wave.open(io.BytesIO(audio_bytes), "rb") as wav:
            channels = wav.getnchannels()
            sample_width = wav.getsampwidth()
            sample_rate = wav.getframerate()
            raw_frames = wav.readframes(wav.getnframes())
    except wave.Error as exc:
        raise SpeechInputError("请上传有效的 WAV 音频文件") from exc

    if sample_width != 2 or not raw_frames or sample_rate <= 0:
        raise SpeechInputError("本地语音识别仅支持 16-bit PCM WAV 音频")

    samples = np.frombuffer(raw_frames, dtype=np.int16).astype(np.float32) / 32768.0
    if channels > 1:
        samples = samples.reshape(-1, channels).mean(axis=1)
    return samples.tolist(), sample_rate


def _encode_wav_pcm16(samples: list[float] | object, sample_rate: int) -> bytes:
    """将 float32 波形编码为标准 16-bit 单声道 WAV 字节，便于浏览器原生播放。"""
    try:
        import numpy as np
    except ImportError as exc:  # pragma: no cover
        raise SpeechProviderError("后端缺少 numpy 依赖，无法编码本地音频") from exc

    arr = np.asarray(samples, dtype=np.float32)
    clipped = np.clip(arr, -1.0, 1.0)
    pcm16 = (clipped * 32767.0).astype(np.int16)
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(sample_rate)
        wav.writeframes(pcm16.tobytes())
    return buf.getvalue()


def _find_sensevoice_files(model_dir: Path) -> tuple[Path, Path]:
    if not is_sensevoice_ready(model_dir):
        _sensevoice_manager.schedule_background_download(model_dir)
        raise SpeechProviderError("语音识别模型正在后台下载中，请稍候片刻再试")
    onnx_candidates = [
        model_dir / "model.int8.onnx",
        model_dir / "model.onnx",
        *sorted(model_dir.glob("*.onnx")),
    ]
    model_file = next(p for p in onnx_candidates if p.is_file())
    tokens_file = model_dir / "tokens.txt"
    return model_file, tokens_file


def _load_sensevoice_recognizer(model_dir: Path, num_threads: int) -> object:
    global _asr_recognizer
    cache_key = str(model_dir.resolve())
    with _asr_cache_lock:
        if _asr_recognizer is not None and _asr_recognizer[0] == cache_key:
            return _asr_recognizer[1]

    with _asr_load_lock:
        with _asr_cache_lock:
            if _asr_recognizer is not None and _asr_recognizer[0] == cache_key:
                return _asr_recognizer[1]
        try:
            import sherpa_onnx
        except ImportError as exc:
            raise SpeechProviderError("后端尚未安装 sherpa-onnx，请执行 pip install sherpa-onnx") from exc

        model_file, tokens_file = _find_sensevoice_files(model_dir)
        recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=str(model_file),
            tokens=str(tokens_file),
            num_threads=num_threads,
            use_itn=True,
            debug=False,
        )
        with _asr_cache_lock:
            _asr_recognizer = (cache_key, recognizer)
        logger.info("已加载本地 SenseVoiceSmall 语音识别模型", model_file=str(model_file))
        return recognizer


async def transcribe_local_sensevoice(model_dir: Path, audio_bytes: bytes, *, num_threads: int = 2) -> str:
    """使用 sherpa-onnx + SenseVoiceSmall 在本地 CPU 离线转写 WAV 音频。"""
    def _run() -> str:
        samples, sample_rate = _decode_wav_mono_float32(audio_bytes)
        recognizer = _load_sensevoice_recognizer(model_dir, num_threads)
        with _asr_inference_sem:
            stream = recognizer.create_stream()  # type: ignore[attr-defined]
            stream.accept_waveform(sample_rate, samples)
            recognizer.decode_stream(stream)  # type: ignore[attr-defined]
            return str(getattr(stream.result, "text", "") or "").strip()

    return await asyncio.to_thread(_run)


def remove_onnx_voice_dir(voice_dir: Path) -> None:
    """清理本地音色缓存/目录并同步失效缓存。"""
    key_prefix = str(voice_dir.resolve())
    with _tts_cache_lock:
        for key in [k for k in _tts_cache if k[0] == key_prefix]:
            _tts_cache.pop(key, None)
        for key in [k for k in _tts_key_locks if k[0] == key_prefix]:
            _tts_key_locks.pop(key, None)
    shutil.rmtree(voice_dir, ignore_errors=True)


def _get_tts_key_lock(cache_key: tuple[str, int]) -> threading.Lock:
    with _tts_cache_lock:
        lock = _tts_key_locks.get(cache_key)
        if lock is None:
            lock = threading.Lock()
            _tts_key_locks[cache_key] = lock
        return lock


def _load_local_onnx_tts(
    voice_dir: Path,
    num_threads: int,
    *,
    is_builtin_huayan: bool = False,
) -> object:
    if not is_offline_tts_ready(voice_dir):
        if is_builtin_huayan:
            _offline_tts_manager.schedule_background_download(voice_dir)
            raise SpeechProviderError("华研语音模型正在后台下载中，请稍候片刻再试")
        raise SpeechProviderError("该音色模型文件已缺失，请重新导入")

    onnx_file, tokens_file, espeak_dir = find_onnx_voice_assets(voice_dir)
    cache_key = (str(voice_dir.resolve()), onnx_file.stat().st_mtime_ns)

    # 快路径：已缓存直接命中，不阻塞于其他音色的冷加载
    with _tts_cache_lock:
        cached = _tts_cache.get(cache_key)
        if cached is not None:
            _tts_cache.move_to_end(cache_key)
            return cached

    # 慢路径：仅针对同一 cache_key 串行初始化，避免重 I/O 占用全局缓存锁
    key_lock = _get_tts_key_lock(cache_key)
    with key_lock:
        with _tts_cache_lock:
            cached = _tts_cache.get(cache_key)
            if cached is not None:
                _tts_cache.move_to_end(cache_key)
                return cached
        try:
            import sherpa_onnx
        except ImportError as exc:
            raise SpeechProviderError("后端尚未安装 sherpa-onnx，请执行 pip install sherpa-onnx") from exc

        vits_cfg = sherpa_onnx.OfflineTtsVitsModelConfig(
            model=str(onnx_file),
            tokens=str(tokens_file),
            data_dir=str(espeak_dir) if espeak_dir is not None else "",
        )
        tts_cfg = sherpa_onnx.OfflineTtsConfig(
            model=sherpa_onnx.OfflineTtsModelConfig(
                vits=vits_cfg,
                num_threads=num_threads,
                provider="cpu",
            ),
            max_num_sentences=1,
        )
        engine = sherpa_onnx.OfflineTts(tts_cfg)
        with _tts_cache_lock:
            _tts_cache[cache_key] = engine
            while len(_tts_cache) > _TTS_CACHE_MAX:
                evicted_key, _ = _tts_cache.popitem(last=False)
                _tts_key_locks.pop(evicted_key, None)
        logger.info("已加载本地 ONNX 语音合成模型", model_file=str(onnx_file))
        return engine


async def synthesize_local_onnx_wav(
    voice_dir: Path,
    text: str,
    *,
    num_threads: int = 2,
    speed: float = 1.0,
    is_builtin_huayan: bool = False,
) -> AsyncGenerator[bytes, None]:
    """使用本地 sherpa-onnx OfflineTts 合成 WAV 音频字节，支持语速调节（0.8x~1.4x）。"""
    def _run() -> bytes:
        engine = _load_local_onnx_tts(voice_dir, num_threads, is_builtin_huayan=is_builtin_huayan)
        with _tts_inference_sem:
            audio = engine.generate(text, sid=0, speed=speed)  # type: ignore[attr-defined]
        samples = getattr(audio, "samples", None)
        sample_rate = int(getattr(audio, "sample_rate", 22050))
        if not samples:
            raise SpeechProviderError("语音模型未产出音频，请重试")
        return _encode_wav_pcm16(samples, sample_rate)

    wav_bytes = await asyncio.to_thread(_run)
    chunk_size = 64 * 1024
    for offset in range(0, len(wav_bytes), chunk_size):
        yield wav_bytes[offset:offset + chunk_size]


class SherpaOnnxTtsAdapter:
    """基于本地 sherpa-onnx 的 TtsAdapter 实现。"""

    media_type = "audio/wav"

    def __init__(
        self,
        voice_dir: Path,
        *,
        num_threads: int = 2,
        is_builtin_huayan: bool = False,
        synthesizer: Callable[..., AsyncGenerator[bytes, None]] = synthesize_local_onnx_wav,
    ) -> None:
        self._voice_dir = voice_dir
        self._num_threads = num_threads
        self._is_builtin_huayan = is_builtin_huayan
        self._synthesizer = synthesizer

    @property
    def name(self) -> str:
        return "sherpa-onnx:huayan" if self._is_builtin_huayan else f"sherpa-onnx:{self._voice_dir.name}"

    def is_available(self) -> bool:
        return is_offline_tts_ready(self._voice_dir)

    def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        return self._synthesizer(
            self._voice_dir,
            request.text,
            num_threads=self._num_threads,
            speed=request.speed,
            is_builtin_huayan=self._is_builtin_huayan,
        )
