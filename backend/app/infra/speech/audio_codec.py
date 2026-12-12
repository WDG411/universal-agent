# 纯音频编解码原语：负责 16kHz PCM WAV 校验、8kHz 抗混叠降采样与 Data URI 重编码，无网络依赖。

from __future__ import annotations

from array import array
import base64
import io
import struct
from sys import byteorder
import wave

AUDIO_SAMPLE_RATE = 16_000
AUDIO_SAMPLE_BYTES = 2
WAV_HEADER_ALLOWANCE = 4_096
ASR_MAX_SECONDS = 45
ENROLL_MIN_SECONDS = 10
ENROLL_MAX_SECONDS = 60

MAX_ASR_WAV_BYTES = ASR_MAX_SECONDS * AUDIO_SAMPLE_RATE * AUDIO_SAMPLE_BYTES + WAV_HEADER_ALLOWANCE
MAX_ENROLL_WAV_BYTES = ENROLL_MAX_SECONDS * AUDIO_SAMPLE_RATE * AUDIO_SAMPLE_BYTES + WAV_HEADER_ALLOWANCE


class SpeechProviderError(Exception):
    """A provider failure whose message can be shown to the user."""


class SpeechInputError(SpeechProviderError):
    """Invalid audio, model selection, or synthesis text."""


class SpeechEmptyAudioError(SpeechProviderError):
    """TTS 引擎正常结束但未产出任何音频帧。"""


def read_pcm(audio: bytes, *, min_seconds: int, max_seconds: int) -> bytes:
    """校验 16 kHz / 单声道 / 16 位 PCM WAV 并提取纯净 PCM 字节流。"""
    if len(audio) > max_seconds * AUDIO_SAMPLE_RATE * AUDIO_SAMPLE_BYTES + WAV_HEADER_ALLOWANCE:
        raise SpeechInputError(f"音频时长不能超过 {max_seconds} 秒")
    if len(audio) < 12 or int.from_bytes(audio[4:8], "little") + 8 != len(audio):
        raise SpeechInputError("WAV 文件不完整")
    try:
        with wave.open(io.BytesIO(audio), "rb") as wav:
            if (wav.getnchannels(), wav.getsampwidth(), wav.getframerate(), wav.getcomptype()) != (
                1, AUDIO_SAMPLE_BYTES, AUDIO_SAMPLE_RATE, "NONE",
            ):
                raise SpeechInputError("请提供 16 kHz、单声道、16 位 PCM WAV 音频")
            frame_count = wav.getnframes()
            if not max(1, min_seconds * AUDIO_SAMPLE_RATE) <= frame_count <= max_seconds * AUDIO_SAMPLE_RATE:
                if min_seconds:
                    raise SpeechInputError(f"参考录音时长应为 {min_seconds} 至 {max_seconds} 秒")
                raise SpeechInputError(f"请提供一段不超过 {max_seconds} 秒的录音")
            pcm = wav.readframes(frame_count + 1)
    except (wave.Error, EOFError, struct.error):
        raise SpeechInputError("无法读取 WAV 音频") from None
    if len(pcm) != frame_count * AUDIO_SAMPLE_BYTES:
        raise SpeechInputError("WAV 音频数据不完整")
    return pcm


def downsample_pcm_8k(pcm: bytes) -> bytes:
    """Apply a four-tap low-pass filter before decimating 16 kHz PCM by two to reduce aliasing."""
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


def wav_data_uri(pcm: bytes) -> str:
    """Re-encode validated samples so ancillary WAV chunks never leave the app."""
    data = io.BytesIO()
    with wave.open(data, "wb") as wav:
        wav.setparams((1, AUDIO_SAMPLE_BYTES, AUDIO_SAMPLE_RATE, 0, "NONE", "not compressed"))
        wav.writeframes(pcm)
    return f"data:audio/wav;base64,{base64.b64encode(data.getvalue()).decode('ascii')}"
