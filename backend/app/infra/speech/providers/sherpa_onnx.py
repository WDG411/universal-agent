"""本地 sherpa-onnx 离线语音识别（SenseVoiceSmall）与多架构语音合成（Kokoro / Matcha / Piper VITS）适配器。

并发与锁设计：
- 模型加载采用「缓存快路径 + per-key singleflight 锁」，重初始化不占用全局缓存字典锁；
- 多说话人模型（如 Kokoro-v1.1-zh 的 103 说话人）共享同一份缓存的 OfflineTts 实例，切换音色零冷启动；
- CPU 推理通过有界信号量（BoundedSemaphore）限制并发数，避免高并发语音请求打满线程或竞争底层推理实例。
"""

from __future__ import annotations

import asyncio
from collections import OrderedDict
from collections.abc import AsyncGenerator, Callable
from dataclasses import dataclass
import io
import json
from pathlib import Path
import shutil
import threading
import wave

from app.core.logging import get_logger

from ..archive_manager import (
    _kokoro_manager,
    _sensevoice_manager,
    is_kokoro_ready,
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


@dataclass(frozen=True, slots=True)
class BuiltinKokoroVoice:
    """内置本地 Kokoro-v1.1-zh 多语种音色（24kHz 原生采样率，纯 CPU 高拟真）。"""

    id: str
    sid: int
    speaker_code: str
    label: str
    preview_text: str


# kokoro-multi-lang-v1_1 (hexgrad/Kokoro-82M-v1.1-zh) 官方说话人 ID 映射：
# zf_*（中文女声）位于 3..57，zm_*（中文男声）位于 58..102。
BUILTIN_KOKORO_VOICES: tuple[BuiltinKokoroVoice, ...] = (
    BuiltinKokoroVoice(
        id="local:kokoro:zf_001",
        sid=3,
        speaker_code="zf_001",
        label="Kokoro 晴岚",
        preview_text="你好，我是晴岚，本地高拟真音色，你可以直接跟我说话。",
    ),
    BuiltinKokoroVoice(
        id="local:kokoro:zf_002",
        sid=4,
        speaker_code="zf_002",
        label="Kokoro 温婉",
        preview_text="你好，我是温婉，你可以直接跟我说话。",
    ),
    BuiltinKokoroVoice(
        id="local:kokoro:zf_003",
        sid=5,
        speaker_code="zf_003",
        label="Kokoro 轻语",
        preview_text="你好，我是轻语，你可以直接跟我说话。",
    ),
    BuiltinKokoroVoice(
        id="local:kokoro:zm_009",
        sid=58,
        speaker_code="zm_009",
        label="Kokoro 沉稳",
        preview_text="你好，我是沉稳，本地高拟真男声，你可以直接跟我说话。",
    ),
    BuiltinKokoroVoice(
        id="local:kokoro:zm_010",
        sid=59,
        speaker_code="zm_010",
        label="Kokoro 朗润",
        preview_text="你好，我是朗润，你可以直接跟我说话。",
    ),
)
_KOKORO_VOICE_BY_ID: dict[str, BuiltinKokoroVoice] = {v.id: v for v in BUILTIN_KOKORO_VOICES}


def get_builtin_kokoro_voice(model_id: str) -> BuiltinKokoroVoice | None:
    return _KOKORO_VOICE_BY_ID.get(model_id)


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
    """将 float32 波形做 NaN 清洗、峰值防削波与 5ms 首尾淡入淡出后编码为标准 16-bit 单声道 WAV。"""
    try:
        import numpy as np
    except ImportError as exc:  # pragma: no cover
        raise SpeechProviderError("后端缺少 numpy 依赖，无法编码本地音频") from exc

    arr = np.asarray(samples, dtype=np.float32)
    arr = np.nan_to_num(arr, nan=0.0, posinf=1.0, neginf=-1.0)
    if arr.size > 0:
        peak = float(np.max(np.abs(arr)))
        if peak > 0.98:
            arr = arr * (0.98 / peak)
        fade_samples = min(int(sample_rate * 0.005), arr.size // 4)
        if fade_samples > 1:
            ramp = np.linspace(0.0, 1.0, fade_samples, dtype=np.float32)
            arr = arr.copy()
            arr[:fade_samples] *= ramp
            arr[-fade_samples:] *= ramp[::-1]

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


def _read_manifest_sid(voice_dir: Path, default_sid: int = 0) -> int:
    manifest_path = next((p for p in sorted(voice_dir.rglob("manifest.json")) if p.is_file()), None)
    if manifest_path is None:
        return default_sid
    try:
        data = json.loads(manifest_path.read_text(encoding="utf-8"))
        if isinstance(data, dict) and isinstance(data.get("sid"), int) and data["sid"] >= 0:
            return int(data["sid"])
    except Exception:  # noqa: BLE001
        return default_sid
    return default_sid


def _collect_rule_fsts(voice_dir: Path) -> str:
    preferred_order = ("phone-zh.fst", "date-zh.fst", "number-zh.fst")
    found: list[Path] = []
    seen: set[Path] = set()
    for name in preferred_order:
        for candidate in sorted(voice_dir.rglob(name)):
            if candidate.is_file() and candidate not in seen:
                found.append(candidate)
                seen.add(candidate)
    for candidate in sorted(voice_dir.rglob("*.fst")):
        if candidate.is_file() and candidate not in seen:
            found.append(candidate)
            seen.add(candidate)
    return ",".join(str(p) for p in found)


def _collect_lexicons(voice_dir: Path) -> str:
    preferred_order = ("lexicon-us-en.txt", "lexicon-zh.txt", "lexicon.txt")
    found: list[Path] = []
    seen: set[Path] = set()
    for name in preferred_order:
        for candidate in sorted(voice_dir.rglob(name)):
            if candidate.is_file() and candidate not in seen:
                found.append(candidate)
                seen.add(candidate)
    return ",".join(str(p) for p in found)


def _build_sherpa_tts_config(
    sherpa_onnx: object,
    voice_dir: Path,
    num_threads: int,
) -> tuple[object, str, Path]:
    """按目录内资产自动识别 Kokoro / Matcha / Piper VITS 并构建对应的 OfflineTtsConfig。"""
    onnx_files = sorted(p for p in voice_dir.rglob("*.onnx") if p.is_file())
    tokens_files = sorted(p for p in voice_dir.rglob("tokens.txt") if p.is_file())
    if not onnx_files:
        raise SpeechInputError("音色包中未找到 .onnx 模型文件")
    if not tokens_files:
        raise SpeechInputError("音色包中未找到 tokens.txt 词表文件")

    tokens_file = tokens_files[0]
    espeak_dir = next((p for p in sorted(voice_dir.rglob("espeak-ng-data")) if p.is_dir()), None)
    dict_dir = next((p for p in sorted(voice_dir.rglob("dict")) if p.is_dir()), None)
    voices_bin = next((p for p in sorted(voice_dir.rglob("voices.bin")) if p.is_file()), None)
    rule_fsts = _collect_rule_fsts(voice_dir)
    lexicons = _collect_lexicons(voice_dir)

    # 1. Kokoro 多语种架构（voices.bin + model.onnx + tokens.txt）
    if voices_bin is not None and hasattr(sherpa_onnx, "OfflineTtsKokoroModelConfig"):
        # 优先选择 FP32 model.onnx，规避 int8 短文本 STFT NaN 问题
        preferred_kokoro = next((p for p in onnx_files if p.name == "model.onnx"), onnx_files[0])
        kokoro_kwargs: dict[str, object] = {
            "model": str(preferred_kokoro),
            "voices": str(voices_bin),
            "tokens": str(tokens_file),
            "data_dir": str(espeak_dir) if espeak_dir is not None else "",
        }
        if dict_dir is not None:
            kokoro_kwargs["dict_dir"] = str(dict_dir)
        if lexicons:
            kokoro_kwargs["lexicon"] = lexicons
        kokoro_cfg = sherpa_onnx.OfflineTtsKokoroModelConfig(**kokoro_kwargs)  # type: ignore[attr-defined]
        tts_cfg = sherpa_onnx.OfflineTtsConfig(  # type: ignore[attr-defined]
            model=sherpa_onnx.OfflineTtsModelConfig(  # type: ignore[attr-defined]
                kokoro=kokoro_cfg,
                num_threads=num_threads,
                provider="cpu",
            ),
            rule_fsts=rule_fsts,
            max_num_sentences=1,
        )
        return tts_cfg, "kokoro", preferred_kokoro

    # 2. Matcha-TTS 架构（声学模型 model-steps-*.onnx + 声码器 vocos*.onnx）
    vocoder_file = next((p for p in onnx_files if "vocos" in p.name.lower() or "hifigan" in p.name.lower()), None)
    acoustic_file = next((p for p in onnx_files if p != vocoder_file), None)
    if vocoder_file is not None and acoustic_file is not None and hasattr(sherpa_onnx, "OfflineTtsMatchaModelConfig"):
        matcha_kwargs: dict[str, object] = {
            "acoustic_model": str(acoustic_file),
            "vocoder": str(vocoder_file),
            "tokens": str(tokens_file),
            "data_dir": str(espeak_dir) if espeak_dir is not None else "",
        }
        if dict_dir is not None:
            matcha_kwargs["dict_dir"] = str(dict_dir)
        if lexicons:
            matcha_kwargs["lexicon"] = lexicons
        matcha_cfg = sherpa_onnx.OfflineTtsMatchaModelConfig(**matcha_kwargs)  # type: ignore[attr-defined]
        tts_cfg = sherpa_onnx.OfflineTtsConfig(  # type: ignore[attr-defined]
            model=sherpa_onnx.OfflineTtsModelConfig(  # type: ignore[attr-defined]
                matcha=matcha_cfg,
                num_threads=num_threads,
                provider="cpu",
            ),
            rule_fsts=rule_fsts,
            max_num_sentences=1,
        )
        return tts_cfg, "matcha", acoustic_file

    # 3. Piper / VITS 默认架构
    onnx_file, tokens_file, espeak_dir = find_onnx_voice_assets(voice_dir)
    vits_kwargs: dict[str, object] = {
        "model": str(onnx_file),
        "tokens": str(tokens_file),
        "data_dir": str(espeak_dir) if espeak_dir is not None else "",
    }
    if lexicons:
        vits_kwargs["lexicon"] = lexicons
    if dict_dir is not None:
        vits_kwargs["dict_dir"] = str(dict_dir)
    vits_cfg = sherpa_onnx.OfflineTtsVitsModelConfig(**vits_kwargs)  # type: ignore[attr-defined]
    tts_cfg = sherpa_onnx.OfflineTtsConfig(  # type: ignore[attr-defined]
        model=sherpa_onnx.OfflineTtsModelConfig(  # type: ignore[attr-defined]
            vits=vits_cfg,
            num_threads=num_threads,
            provider="cpu",
        ),
        rule_fsts=rule_fsts,
        max_num_sentences=1,
    )
    return tts_cfg, "vits", onnx_file


def _load_local_onnx_tts(
    voice_dir: Path,
    num_threads: int,
) -> object:
    if not is_offline_tts_ready(voice_dir):
        raise SpeechProviderError("该音色模型文件已缺失，请重新导入")

    onnx_file, _, _ = find_onnx_voice_assets(voice_dir)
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

        tts_cfg, engine_kind, primary_onnx = _build_sherpa_tts_config(sherpa_onnx, voice_dir, num_threads)
        engine = sherpa_onnx.OfflineTts(tts_cfg)
        with _tts_cache_lock:
            _tts_cache[cache_key] = engine
            while len(_tts_cache) > _TTS_CACHE_MAX:
                evicted_key, _ = _tts_cache.popitem(last=False)
                _tts_key_locks.pop(evicted_key, None)
        logger.info("已加载本地 ONNX 语音合成模型", engine=engine_kind, model_file=str(primary_onnx))
        return engine


async def synthesize_local_onnx_wav(
    voice_dir: Path,
    text: str,
    *,
    num_threads: int = 2,
    speed: float = 1.0,
    sid: int | None = None,
) -> AsyncGenerator[bytes, None]:
    """使用本地 sherpa-onnx（Kokoro / Matcha / VITS）合成 WAV 音频字节，支持语速与多说话人 sid。"""
    def _run() -> bytes:
        engine = _load_local_onnx_tts(voice_dir, num_threads)
        resolved_sid = sid if sid is not None else _read_manifest_sid(voice_dir, default_sid=0)
        with _tts_inference_sem:
            audio = engine.generate(text, sid=resolved_sid, speed=speed)  # type: ignore[attr-defined]
        samples = getattr(audio, "samples", None)
        sample_rate = int(getattr(audio, "sample_rate", 24000))
        if not samples:
            raise SpeechProviderError("语音模型未产出音频，请重试")
        return _encode_wav_pcm16(samples, sample_rate)

    wav_bytes = await asyncio.to_thread(_run)
    chunk_size = 64 * 1024
    for offset in range(0, len(wav_bytes), chunk_size):
        yield wav_bytes[offset:offset + chunk_size]


class SherpaOnnxTtsAdapter:
    """基于本地 sherpa-onnx（Kokoro / Matcha / Piper VITS）的 TtsAdapter 实现。"""

    media_type = "audio/wav"

    def __init__(
        self,
        voice_dir: Path,
        *,
        num_threads: int = 2,
        sid: int | None = None,
        synthesizer: Callable[..., AsyncGenerator[bytes, None]] = synthesize_local_onnx_wav,
    ) -> None:
        self._voice_dir = voice_dir
        self._num_threads = num_threads
        self._sid = sid
        self._synthesizer = synthesizer

    @property
    def name(self) -> str:
        suffix = f":sid={self._sid}" if self._sid is not None else ""
        return f"sherpa-onnx:{self._voice_dir.name}{suffix}"

    def is_available(self) -> bool:
        return is_offline_tts_ready(self._voice_dir)

    def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        return self._synthesizer(
            self._voice_dir,
            request.text,
            num_threads=self._num_threads,
            speed=request.speed,
            sid=self._sid,
        )


class KokoroSystemTtsAdapter:
    """内置本地 Kokoro-v1.1-zh 系统音色适配器：未就绪时触发后台非阻塞下载，就绪后零冷启动复用单实例。"""

    media_type = "audio/wav"

    def __init__(
        self,
        model_dir: Path,
        *,
        sid: int,
        speaker_code: str,
        num_threads: int = 2,
        synthesizer: Callable[..., AsyncGenerator[bytes, None]] = synthesize_local_onnx_wav,
    ) -> None:
        self._model_dir = model_dir
        self._sid = sid
        self._speaker_code = speaker_code
        self._num_threads = num_threads
        self._synthesizer = synthesizer

    @property
    def name(self) -> str:
        return f"kokoro:{self._speaker_code}"

    def is_available(self) -> bool:
        return is_kokoro_ready(self._model_dir)

    async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        if not is_kokoro_ready(self._model_dir):
            _kokoro_manager.schedule_background_download(self._model_dir)
            raise SpeechProviderError("本地 Kokoro 音色模型正在后台下载中，请稍候片刻再试")
        async for chunk in self._synthesizer(
            self._model_dir,
            request.text,
            num_threads=self._num_threads,
            speed=request.speed,
            sid=self._sid,
        ):
            yield chunk
