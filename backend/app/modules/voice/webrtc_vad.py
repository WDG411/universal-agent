"""LiveKit WebRTC 服务端低延迟自适应底噪 VAD 分段器。"""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass

import numpy as np

from app.infra.speech import MAX_ASR_WAV_BYTES, pcm16_to_wav


@dataclass(frozen=True, slots=True)
class ServerVadResult:
    """服务端 16kHz PCM 帧 VAD 判定结果。"""

    speech_started: bool = False
    speech_ended: bool = False
    barge_in: bool = False
    utterance_wav: bytes | None = None
    pre_roll_pcm: bytes | None = None
    amplitude: float = 0.0


class ServerVadSegmenter:
    """服务端低延迟自适应底噪 VAD 分段器（与 Android/Web 本地 420ms 尾静音切分对齐）。

    直接消费 LiveKit 解码后的 16kHz 单声道 PCM16 帧，结合非语音帧 EMA 底噪追踪、
    动态 SNR 门限以及过零率（ZCR）语音合理性守卫，消除 LiveKit SFU
    ActiveSpeakersChanged 的 ~2s 静默保持滞后，同时抑制稳态背景噪声与高频嘶声误触发。
    """

    def __init__(
        self,
        *,
        sample_rate: int = 16_000,
        speech_rms_threshold: float = 0.022,
        barge_in_rms_threshold: float = 0.045,
        barge_in_min_ms: float = 180.0,
        silence_end_ms: float = 300.0,
        min_speech_ms: float = 260.0,
        pre_roll_ms: float = 200.0,
        max_utterance_ms: float = 30_000.0,
        speech_snr_ratio: float = 2.4,
        barge_in_snr_ratio: float = 3.2,
        initial_noise_floor_rms: float = 0.008,
        noise_floor_min: float = 0.003,
        noise_floor_max: float = 0.08,
        noise_alpha_up: float = 0.04,
        noise_alpha_down: float = 0.15,
        zcr_min: float = 0.008,
        zcr_max: float = 0.42,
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

    def feed(self, raw: bytes, *, ai_active: bool = False) -> ServerVadResult:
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
                        self._in_speech = True
                        self._speech_buf.clear()
                        for chunk in self._pre_roll:
                            self._speech_buf.extend(chunk)
                        pre_roll_bytes = bytes(self._speech_buf)
                        self._pre_roll.clear()
                        self._pre_roll_bytes = 0
                        self._speech_ms = self._barge_in_accum_ms
                        self._silence_ms = 0.0
                        self._barge_in_accum_ms = 0.0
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
                self._in_speech = True
                self._speech_buf.clear()
                for chunk in self._pre_roll:
                    self._speech_buf.extend(chunk)
                pre_roll_bytes = bytes(self._speech_buf)
                self._pre_roll.clear()
                self._pre_roll_bytes = 0
                self._speech_ms = frame_ms
                self._silence_ms = 0.0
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
        return wav


_ServerVadResult = ServerVadResult
_ServerVadSegmenter = ServerVadSegmenter
