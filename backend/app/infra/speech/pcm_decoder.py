"""纯音频流式解码基础设施：将上游流式 MP3 / WAV 分片增量解码并重采样为 24kHz/16bit 单声道 PCM，并提供 16kHz PCM 封装 WAV 原语。"""

from __future__ import annotations

from contextlib import suppress
import struct

import av
import numpy as np

PCM_STREAM_SAMPLE_RATE = 24_000
PCM_STREAM_MEDIA_TYPE = f"audio/pcm;rate={PCM_STREAM_SAMPLE_RATE};channels=1;bits=16"
PCM_MIN_EMIT_BYTES = 1_920  # 40ms @ 24kHz s16le mono (48,000 B/s，对齐 LiveKit 20ms 帧倍数以降低首包缓冲延迟)


def pcm16_to_wav(pcm: bytes, sample_rate: int = 16_000) -> bytes:
    """将 16-bit 单声道原始 PCM 字节流封装为标准 RIFF WAV。"""
    header = struct.pack(
        "<4sI4s4sIHHIIHH4sI",
        b"RIFF",
        36 + len(pcm),
        b"WAVE",
        b"fmt ",
        16,
        1,  # PCM
        1,  # Mono
        sample_rate,
        sample_rate * 2,
        2,
        16,
        b"data",
        len(pcm),
    )
    return header + pcm


class StreamingPcmDecoder:
    """将上游流式 MP3 / WAV 分片增量解码并重采样为 24kHz 16-bit 单声道 PCM 分片。"""

    def __init__(
        self,
        media_type: str,
        *,
        target_rate: int = PCM_STREAM_SAMPLE_RATE,
        min_emit_bytes: int = PCM_MIN_EMIT_BYTES,
    ) -> None:
        self._media_type = media_type.lower()
        self._target_rate = target_rate
        self._min_emit_bytes = min_emit_bytes
        self._is_wav = "wav" in self._media_type
        self._is_mp3 = "mpeg" in self._media_type or "mp3" in self._media_type
        self._out_buf = bytearray()

        self._mp3_codec = av.CodecContext.create("mp3", "r") if self._is_mp3 else None
        self._resampler = av.AudioResampler(format="s16", layout="mono", rate=target_rate)

        self._wav_header_buf = bytearray()
        self._wav_header_parsed = False
        self._wav_rate = target_rate
        self._wav_channels = 1
        self._wav_bits = 16
        self._wav_remainder = bytearray()

    @staticmethod
    def supports_media_type(media_type: str) -> bool:
        lowered = media_type.lower()
        return "mpeg" in lowered or "mp3" in lowered or "wav" in lowered

    def _drain_ready_chunks(self, *, flush: bool = False) -> list[bytes]:
        chunks: list[bytes] = []
        while len(self._out_buf) >= self._min_emit_bytes:
            take = self._min_emit_bytes - (self._min_emit_bytes % 2)
            chunks.append(bytes(self._out_buf[:take]))
            del self._out_buf[:take]
        if flush and len(self._out_buf) >= 2:
            even_len = len(self._out_buf) - (len(self._out_buf) % 2)
            chunks.append(bytes(self._out_buf[:even_len]))
            self._out_buf.clear()
        return chunks

    def _append_resampled_frame(self, rf: av.AudioFrame) -> None:
        valid_bytes = rf.samples * 2
        if valid_bytes > 0:
            self._out_buf.extend(memoryview(rf.planes[0])[:valid_bytes])

    def _push_audio_frame(self, af: av.AudioFrame) -> None:
        for rf in self._resampler.resample(af):
            self._append_resampled_frame(rf)

    def _feed_mp3(self, data: bytes) -> None:
        assert self._mp3_codec is not None
        for pkt in self._mp3_codec.parse(data):
            try:
                for af in self._mp3_codec.decode(pkt):
                    self._push_audio_frame(af)
            except av.InvalidDataError:
                continue

    def _feed_wav_pcm(self, pcm_bytes: bytes) -> None:
        if not pcm_bytes or self._wav_bits != 16:
            return
        frame_bytes = 2 * self._wav_channels
        self._wav_remainder.extend(pcm_bytes)
        usable = len(self._wav_remainder) - (len(self._wav_remainder) % frame_bytes)
        if usable <= 0:
            return
        raw = bytes(self._wav_remainder[:usable])
        del self._wav_remainder[:usable]

        if self._wav_rate == self._target_rate and self._wav_channels == 1:
            self._out_buf.extend(raw)
            return

        arr = np.frombuffer(raw, dtype=np.int16)
        if self._wav_channels > 1:
            arr = arr.reshape(-1, self._wav_channels).mean(axis=1).astype(np.int16)
        af = av.AudioFrame.from_ndarray(arr.reshape(1, -1), format="s16", layout="mono")
        af.sample_rate = self._wav_rate
        self._push_audio_frame(af)

    def _parse_wav_header(self) -> bytes | None:
        buf = self._wav_header_buf
        if len(buf) < 44 or buf[:4] != b"RIFF" or buf[8:12] != b"WAVE":
            return None
        pos = 12
        while pos + 8 <= len(buf):
            chunk_id = bytes(buf[pos:pos + 4])
            chunk_size = struct.unpack_from("<I", buf, pos + 4)[0]
            pos += 8
            if chunk_id == b"fmt ":
                if pos + chunk_size > len(buf):
                    return None
                if chunk_size >= 16:
                    _, channels, sample_rate, _, _, bits = struct.unpack_from("<HHIIHH", buf, pos)
                    self._wav_channels = max(1, int(channels))
                    self._wav_rate = max(8_000, int(sample_rate))
                    self._wav_bits = int(bits)
                pos += chunk_size + (chunk_size % 2)
            elif chunk_id == b"data":
                self._wav_header_parsed = True
                return bytes(buf[pos:])
            else:
                if pos + chunk_size > len(buf):
                    return None
                pos += chunk_size + (chunk_size % 2)
        return None

    def feed(self, data: bytes) -> list[bytes]:
        if not data:
            return []
        if self._is_mp3:
            self._feed_mp3(data)
            return self._drain_ready_chunks(flush=False)
        if self._is_wav:
            if not self._wav_header_parsed:
                self._wav_header_buf.extend(data)
                initial_pcm = self._parse_wav_header()
                if initial_pcm is None:
                    return []
                self._wav_header_buf.clear()
                self._feed_wav_pcm(initial_pcm)
            else:
                self._feed_wav_pcm(data)
            return self._drain_ready_chunks(flush=False)
        return []

    def flush(self) -> list[bytes]:
        if self._is_mp3 and self._mp3_codec is not None:
            for pkt in self._mp3_codec.parse(b""):
                try:
                    for af in self._mp3_codec.decode(pkt):
                        self._push_audio_frame(af)
                except av.InvalidDataError:
                    continue
            with suppress(av.InvalidDataError, av.EOFError):
                for af in self._mp3_codec.decode(None):
                    self._push_audio_frame(af)
            for rf in self._resampler.resample(None):
                self._append_resampled_frame(rf)
        elif self._is_wav and self._wav_header_parsed:
            for rf in self._resampler.resample(None):
                self._append_resampled_frame(rf)
        return self._drain_ready_chunks(flush=True)


__all__ = [
    "PCM_MIN_EMIT_BYTES",
    "PCM_STREAM_MEDIA_TYPE",
    "PCM_STREAM_SAMPLE_RATE",
    "StreamingPcmDecoder",
    "pcm16_to_wav",
]
