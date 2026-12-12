"""LiveKit WebRTC 服务端神经网络 Silero VAD（含自适应底噪 RMS 回退）分段器。"""

from __future__ import annotations

from collections import deque
from contextlib import suppress
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy as np

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.speech import MAX_ASR_WAV_BYTES, pcm16_to_wav

logger = get_logger(__name__)

_SILERO_WINDOW_SAMPLES = 512


@dataclass(frozen=True, slots=True)
class ServerVadResult:
    """服务端 16kHz PCM 帧 VAD 判定结果。"""

    speech_started: bool = False
    speech_ended: bool = False
    barge_in: bool = False
    utterance_wav: bytes | None = None
    pre_roll_pcm: bytes | None = None
    amplitude: float = 0.0


def _try_create_silero_vad(
    model_path: Path,
    *,
    sample_rate: int,
    threshold: float,
    min_silence_duration: float,
    min_speech_duration: float,
    max_speech_duration: float,
) -> Any | None:
    if not model_path.is_file():
        return None
    try:
        import sherpa_onnx  # type: ignore[import-not-found]

        config = sherpa_onnx.VadModelConfig()
        config.silero_vad.model = str(model_path)
        config.silero_vad.threshold = threshold
        config.silero_vad.min_silence_duration = min_silence_duration
        config.silero_vad.min_speech_duration = min_speech_duration
        config.silero_vad.window_size = _SILERO_WINDOW_SAMPLES
        config.silero_vad.max_speech_duration = max_speech_duration
        config.sample_rate = sample_rate
        config.num_threads = 1
        return sherpa_onnx.VoiceActivityDetector(config, buffer_size_in_seconds=60)
    except Exception as exc:  # noqa: BLE001
        logger.warning("Silero VAD 初始化失败，回退至自适应 RMS VAD", model_path=str(model_path), error=str(exc))
        return None


class ServerVadSegmenter:
    """服务端低延迟 VAD 分段器：优先使用 sherpa-onnx Silero 神经网络 VAD，缺失时回退自适应底噪 RMS+ZCR。

    - Silero 模式：消费 16kHz PCM16 帧（内部按 512 采样点 / 32ms 窗步进），自动免疫风扇/键盘/空调等非人声噪声，
      AI 播报期需持续确认人声（Silero 160ms 起音 + 120ms 确认 = 280ms）且满足基础能量下限才触发打断。
    - RMS 回退模式：结合非语音帧 EMA 底噪追踪、动态 SNR 门限以及过零率（ZCR）语音合理性守卫。
    """

    def __init__(
        self,
        *,
        sample_rate: int = 16_000,
        speech_rms_threshold: float = 0.022,
        barge_in_rms_threshold: float = 0.075,
        barge_in_min_ms: float = 260.0,
        silence_end_ms: float = 420.0,
        min_speech_ms: float = 260.0,
        pre_roll_ms: float = 280.0,
        max_utterance_ms: float = 30_000.0,
        speech_snr_ratio: float = 2.4,
        barge_in_snr_ratio: float = 4.0,
        initial_noise_floor_rms: float = 0.008,
        noise_floor_min: float = 0.003,
        noise_floor_max: float = 0.08,
        noise_alpha_up: float = 0.04,
        noise_alpha_down: float = 0.15,
        zcr_min: float = 0.008,
        zcr_max: float = 0.42,
        use_silero: bool = True,
        silero_model_path: Path | None = None,
        silero_vad: Any | None = None,
        silero_threshold: float = 0.5,
        silero_min_speech_s: float = 0.16,
        silero_barge_in_rms: float = 0.025,
        silero_barge_in_confirm_ms: float = 120.0,
    ) -> None:
        self._sample_rate = sample_rate
        self._speech_rms = speech_rms_threshold
        self._barge_in_rms = barge_in_rms_threshold
        self._barge_in_min_ms = barge_in_min_ms
        self._silence_end_ms = silence_end_ms
        self._min_speech_ms = min_speech_ms
        self._speech_snr_ratio = speech_snr_ratio
        self._barge_in_snr_ratio = barge_in_snr_ratio
        self._noise_floor_min = noise_floor_min
        self._noise_floor_max = noise_floor_max
        self._noise_alpha_up = noise_alpha_up
        self._noise_alpha_down = noise_alpha_down
        self._zcr_min = zcr_min
        self._zcr_max = zcr_max
        self._noise_floor_rms = min(
            noise_floor_max,
            max(noise_floor_min, initial_noise_floor_rms),
        )
        self._pre_roll_max_bytes = int(sample_rate * 2 * pre_roll_ms / 1000.0)
        self._max_utterance_bytes = min(
            MAX_ASR_WAV_BYTES,
            int(sample_rate * 2 * max_utterance_ms / 1000.0),
        )
        self._pre_roll: deque[bytes] = deque()
        self._pre_roll_bytes = 0
        self._speech_buf = bytearray()
        self._in_speech = False
        self._speech_ms = 0.0
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0

        self._silero_barge_in_rms = silero_barge_in_rms
        self._silero_barge_in_confirm_ms = silero_barge_in_confirm_ms
        self._silero_min_speech_ms = silero_min_speech_s * 1000.0
        self._silero_window_size = _SILERO_WINDOW_SAMPLES
        self._silero_residual = np.empty(0, dtype=np.float32)
        if silero_vad is not None:
            self._silero_vad = silero_vad
        elif use_silero:
            resolved_model = (
                silero_model_path
                if silero_model_path is not None
                else (settings.voice.silero_vad_path / "silero_vad.onnx")
            )
            self._silero_vad = _try_create_silero_vad(
                resolved_model,
                sample_rate=sample_rate,
                threshold=silero_threshold,
                min_silence_duration=silence_end_ms / 1000.0,
                min_speech_duration=silero_min_speech_s,
                max_speech_duration=max_utterance_ms / 1000.0,
            )
        else:
            self._silero_vad = None

    @property
    def engine(self) -> str:
        return "silero" if self._silero_vad is not None else "rms"

    @property
    def in_speech(self) -> bool:
        return self._in_speech

    @property
    def noise_floor_rms(self) -> float:
        return self._noise_floor_rms

    @property
    def effective_speech_rms(self) -> float:
        return max(self._speech_rms, self._noise_floor_rms * self._speech_snr_ratio)

    @property
    def effective_barge_in_rms(self) -> float:
        return max(self._barge_in_rms, self._noise_floor_rms * self._barge_in_snr_ratio)

    def reset(self) -> None:
        self._pre_roll.clear()
        self._pre_roll_bytes = 0
        self._speech_buf.clear()
        self._in_speech = False
        self._speech_ms = 0.0
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0
        self._silero_residual = np.empty(0, dtype=np.float32)
        if self._silero_vad is not None:
            with suppress(Exception):
                self._silero_vad.reset()

    def _push_pre_roll(self, raw: bytes) -> None:
        self._pre_roll.append(raw)
        self._pre_roll_bytes += len(raw)
        while self._pre_roll_bytes > self._pre_roll_max_bytes and self._pre_roll:
            removed = self._pre_roll.popleft()
            self._pre_roll_bytes -= len(removed)

    def _update_noise_floor(self, rms: float) -> None:
        alpha = self._noise_alpha_down if rms < self._noise_floor_rms else self._noise_alpha_up
        updated = (1.0 - alpha) * self._noise_floor_rms + alpha * rms
        self._noise_floor_rms = min(self._noise_floor_max, max(self._noise_floor_min, updated))

    def _is_speech_plausible(self, zcr: float) -> bool:
        return self._zcr_min <= zcr <= self._zcr_max

    @staticmethod
    def _analyze_frame(raw: bytes) -> tuple[float, float, float]:
        sample_count = len(raw) // 2
        if sample_count <= 0:
            return 0.0, 0.0, 0.0
        arr = np.frombuffer(raw[: sample_count * 2], dtype="<i2").astype(np.float32)
        rms = float(np.sqrt(np.mean(arr * arr))) / 32768.0
        if sample_count < 2:
            zcr = 0.0
        else:
            signs = arr >= 0.0
            zcr = float(np.count_nonzero(signs[1:] != signs[:-1])) / float(sample_count - 1)
        amplitude = float(min(1.0, max(0.0, rms * 4.0)))
        return rms, zcr, amplitude

    def _enter_speech(self, *, speech_ms: float) -> bytes:
        self._in_speech = True
        self._speech_buf.clear()
        for chunk in self._pre_roll:
            self._speech_buf.extend(chunk)
        pre_roll_bytes = bytes(self._speech_buf)
        self._pre_roll.clear()
        self._pre_roll_bytes = 0
        self._speech_ms = speech_ms
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0
        return pre_roll_bytes

    def _feed_silero(self, raw: bytes, *, ai_active: bool) -> ServerVadResult:
        sample_count = len(raw) // 2
        if sample_count <= 0:
            return ServerVadResult()

        frame_ms = (sample_count * 1000.0) / self._sample_rate
        rms, _, amplitude = self._analyze_frame(raw)

        samples = np.frombuffer(raw[: sample_count * 2], dtype="<i2").astype(np.float32) / 32768.0
        buf = np.concatenate((self._silero_residual, samples)) if self._silero_residual.size else samples

        segment_completed = False
        detected = bool(self._silero_vad.is_speech_detected())
        offset = 0
        win = self._silero_window_size
        while offset + win <= buf.size:
            self._silero_vad.accept_waveform(buf[offset : offset + win])
            offset += win
            detected = bool(self._silero_vad.is_speech_detected())
            while not self._silero_vad.empty():
                segment_completed = True
                self._silero_vad.pop()
        self._silero_residual = buf[offset:].copy() if offset < buf.size else np.empty(0, dtype=np.float32)

        if not self._in_speech:
            self._push_pre_roll(raw)
            if ai_active:
                if detected and rms >= self._silero_barge_in_rms:
                    self._barge_in_accum_ms += frame_ms
                    if self._barge_in_accum_ms >= self._silero_barge_in_confirm_ms:
                        pre_roll_bytes = self._enter_speech(
                            speech_ms=self._silero_min_speech_ms + self._barge_in_accum_ms,
                        )
                        return ServerVadResult(
                            speech_started=True,
                            barge_in=True,
                            pre_roll_pcm=pre_roll_bytes,
                            amplitude=amplitude,
                        )
                else:
                    self._barge_in_accum_ms = 0.0
                return ServerVadResult(amplitude=amplitude)

            self._barge_in_accum_ms = 0.0
            if detected:
                pre_roll_bytes = self._enter_speech(speech_ms=self._silero_min_speech_ms + frame_ms)
                return ServerVadResult(speech_started=True, pre_roll_pcm=pre_roll_bytes, amplitude=amplitude)
            return ServerVadResult(amplitude=amplitude)

        self._speech_buf.extend(raw)
        if detected:
            self._speech_ms += frame_ms

        max_reached = len(self._speech_buf) >= self._max_utterance_bytes
        if segment_completed or max_reached:
            wav: bytes | None = None
            if self._speech_buf:
                wav = pcm16_to_wav(bytes(self._speech_buf), sample_rate=self._sample_rate)
            self._speech_buf.clear()
            self._in_speech = False
            self._speech_ms = 0.0
            self._silence_ms = 0.0
            if max_reached and not segment_completed:
                self._silero_residual = np.empty(0, dtype=np.float32)
                with suppress(Exception):
                    self._silero_vad.reset()
            return ServerVadResult(speech_ended=True, utterance_wav=wav, amplitude=amplitude)

        if not detected:
            self._speech_buf.clear()
            self._in_speech = False
            self._speech_ms = 0.0
            self._silence_ms = 0.0
            return ServerVadResult(speech_ended=True, utterance_wav=None, amplitude=amplitude)

        return ServerVadResult(amplitude=amplitude)

    def feed(self, raw: bytes, *, ai_active: bool = False) -> ServerVadResult:
        if self._silero_vad is not None:
            return self._feed_silero(raw, ai_active=ai_active)

        sample_count = len(raw) // 2
        if sample_count <= 0:
            return ServerVadResult()

        frame_ms = (sample_count * 1000.0) / self._sample_rate
        rms, zcr, amplitude = self._analyze_frame(raw)

        if not self._in_speech:
            self._push_pre_roll(raw)
            speech_plausible = self._is_speech_plausible(zcr)
            if ai_active:
                barge_in_thr = self.effective_barge_in_rms
                if rms >= barge_in_thr and speech_plausible:
                    self._barge_in_accum_ms += frame_ms
                    if self._barge_in_accum_ms >= self._barge_in_min_ms:
                        pre_roll_bytes = self._enter_speech(speech_ms=self._barge_in_accum_ms)
                        return ServerVadResult(
                            speech_started=True,
                            barge_in=True,
                            pre_roll_pcm=pre_roll_bytes,
                            amplitude=amplitude,
                        )
                else:
                    self._barge_in_accum_ms = 0.0
                    if rms < self._noise_floor_rms:
                        self._update_noise_floor(rms)
                return ServerVadResult(amplitude=amplitude)

            self._barge_in_accum_ms = 0.0
            speech_thr = self.effective_speech_rms
            if rms >= speech_thr and speech_plausible:
                pre_roll_bytes = self._enter_speech(speech_ms=frame_ms)
                return ServerVadResult(speech_started=True, pre_roll_pcm=pre_roll_bytes, amplitude=amplitude)
            self._update_noise_floor(rms)
            return ServerVadResult(amplitude=amplitude)

        self._speech_buf.extend(raw)
        speech_thr = self.effective_speech_rms
        if rms >= speech_thr:
            self._speech_ms += frame_ms
            self._silence_ms = 0.0
        else:
            self._silence_ms += frame_ms
            if rms < self._noise_floor_rms:
                self._update_noise_floor(rms)

        if self._silence_ms >= self._silence_end_ms or len(self._speech_buf) >= self._max_utterance_bytes:
            wav: bytes | None = None
            if self._speech_ms >= self._min_speech_ms and self._speech_buf:
                wav = pcm16_to_wav(bytes(self._speech_buf), sample_rate=self._sample_rate)
            self._speech_buf.clear()
            self._in_speech = False
            self._speech_ms = 0.0
            self._silence_ms = 0.0
            return ServerVadResult(speech_ended=True, utterance_wav=wav, amplitude=amplitude)

        return ServerVadResult(amplitude=amplitude)

    def force_flush(self) -> bytes | None:
        """客户端显式提交 speech_end 时，若服务端 VAD 仍在收音则立即切分；若已自动提交则幂等跳过。"""
        wav: bytes | None = None
        if self._in_speech and self._speech_ms >= self._min_speech_ms and self._speech_buf:
            wav = pcm16_to_wav(bytes(self._speech_buf), sample_rate=self._sample_rate)
        self._speech_buf.clear()
        self._in_speech = False
        self._speech_ms = 0.0
        self._silence_ms = 0.0
        self._barge_in_accum_ms = 0.0
        self._silero_residual = np.empty(0, dtype=np.float32)
        if self._silero_vad is not None:
            with suppress(Exception):
                self._silero_vad.reset()
        return wav


_ServerVadResult = ServerVadResult
_ServerVadSegmenter = ServerVadSegmenter
