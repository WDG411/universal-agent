"""系统播报音色目录、ONNX 架构识别与低延迟流式合成回归测试。"""

from __future__ import annotations

import io
from pathlib import Path
import struct
from types import SimpleNamespace
import wave

import numpy as np
import pytest

from app.infra.speech import (
    BUILTIN_EDGE_VOICES,
    EdgeTtsAdapter,
    PCM_MIN_EMIT_BYTES,
    StreamingPcmDecoder,
    get_builtin_edge_voice,
    pcm16_to_wav,
)
from app.infra.speech.providers.sherpa_onnx import (
    _build_sherpa_tts_config,
    _encode_wav_pcm16,
    _read_manifest_sid,
)
from app.modules.voice.pipeline import clean_spoken_fragment
from app.modules.voice.schemas import PlaybackRequest
from app.modules.voice.service import VoiceService


def _fake_sherpa_module() -> SimpleNamespace:
    return SimpleNamespace(
        OfflineTtsMatchaModelConfig=lambda **kwargs: ("matcha_cfg", kwargs),
        OfflineTtsVitsModelConfig=lambda **kwargs: ("vits_cfg", kwargs),
        OfflineTtsModelConfig=lambda **kwargs: ("model_cfg", kwargs),
        OfflineTtsConfig=lambda **kwargs: ("tts_cfg", kwargs),
    )


def test_build_sherpa_tts_config_auto_detects_matcha_and_vits(tmp_path: Path) -> None:
    matcha_dir = tmp_path / "matcha"
    matcha_dir.mkdir()
    (matcha_dir / "model-steps-3.onnx").write_bytes(b"acoustic")
    (matcha_dir / "vocos-16khz-univ.onnx").write_bytes(b"vocoder")
    (matcha_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    (matcha_dir / "lexicon.txt").write_text("测试 c e4 sh i4\n", encoding="utf-8")

    tts_cfg, engine_kind, primary_onnx = _build_sherpa_tts_config(_fake_sherpa_module(), matcha_dir, num_threads=2)
    assert engine_kind == "matcha"
    assert primary_onnx.name == "model-steps-3.onnx"
    _, model_kwargs = tts_cfg[1]["model"]
    _, matcha_kwargs = model_kwargs["matcha"]
    assert matcha_kwargs["acoustic_model"].endswith("model-steps-3.onnx")
    assert matcha_kwargs["vocoder"].endswith("vocos-16khz-univ.onnx")

    vits_dir = tmp_path / "vits"
    vits_dir.mkdir()
    (vits_dir / "zh_CN-huayan-medium.onnx").write_bytes(b"vits")
    (vits_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    (vits_dir / "manifest.json").write_text('{"sid": 7}', encoding="utf-8")

    _, vits_kind, _ = _build_sherpa_tts_config(_fake_sherpa_module(), vits_dir, num_threads=2)
    assert vits_kind == "vits"
    assert _read_manifest_sid(vits_dir) == 7


def test_encode_wav_pcm16_sanitizes_nan_and_applies_edge_fades() -> None:
    samples = [float("nan")] + [0.8] * 1000 + [float("inf")]
    wav_bytes = _encode_wav_pcm16(samples, sample_rate=24_000)
    with wave.open(io.BytesIO(wav_bytes), "rb") as wf:
        assert wf.getframerate() == 24_000
        assert wf.getnchannels() == 1
        pcm = np.frombuffer(wf.readframes(wf.getnframes()), dtype=np.int16)
    # 首尾 5ms 淡入淡出确保无爆音跳变，且所有采样有限
    assert pcm[0] == 0
    assert pcm[-1] == 0
    assert int(np.max(np.abs(pcm))) > 20_000


def test_pcm_decoder_emits_40ms_chunks_for_low_latency() -> None:
    assert PCM_MIN_EMIT_BYTES == 1_920
    # 80ms @ 24kHz s16le mono = 3,840 bytes -> 应拆出 2 个 40ms 分片
    raw_pcm = struct.pack("<" + "h" * 1920, *([1000] * 1920))
    wav_data = pcm16_to_wav(raw_pcm, sample_rate=24_000)
    decoder = StreamingPcmDecoder("audio/wav")
    chunks = decoder.feed(wav_data)
    assert len(chunks) == 2
    assert all(len(c) == 1_920 for c in chunks)


def test_clean_spoken_fragment_strips_urls_tables_and_emojis() -> None:
    raw = "请看表格 | 指标 | 数值 |\n| --- | --- |\n🚀 详情访问 https://example.com/docs?id=1 即可。"
    cleaned = clean_spoken_fragment(raw)
    assert "https://" not in cleaned
    assert "链接见文字" in cleaned
    assert "|" not in cleaned
    assert "🚀" not in cleaned
    assert "指标" in cleaned


@pytest.mark.asyncio
async def test_voice_service_routes_edge_independently_without_cross_fallback() -> None:
    assert [v.id for v in BUILTIN_EDGE_VOICES] == [
        "local:edge-tts:zh-CN-XiaoxiaoNeural",
        "local:edge-tts:zh-CN-YunxiNeural",
        "local:edge-tts:zh-HK-HiuMaanNeural",
    ]
    assert get_builtin_edge_voice("local:edge-tts:zh-CN-XiaoyiNeural") is None
    assert get_builtin_edge_voice("local:edge-tts:zh-TW-HsiaoChenNeural") is None

    svc = VoiceService()
    edge_adapters, _ = await svc._resolve_tts_plan(
        1,
        PlaybackRequest(system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural", text="你好"),
        "你好",
    )
    assert len(edge_adapters) == 1
    assert isinstance(edge_adapters[0], EdgeTtsAdapter)


def test_pcm_decoder_32khz_wav_resampling_has_no_garbage_clipping() -> None:
    """回归：32kHz 流式 WAV 重采样至 24kHz 时必须按 rf.samples*2 截断，禁止读入 FFmpeg 对齐脏字节导致炸麦。"""
    import numpy as np

    sr = 32_000
    t = np.arange(sr) / sr
    samples = (np.sin(2 * np.pi * 440 * t) * 16_000).astype(np.int16)
    wav_data = pcm16_to_wav(samples.tobytes(), sample_rate=sr)

    decoder = StreamingPcmDecoder("audio/wav", min_emit_bytes=960)
    out = bytearray()
    for i in range(0, len(wav_data), 4096):
        for chunk in decoder.feed(wav_data[i:i + 4096]):
            out.extend(chunk)
    for chunk in decoder.flush():
        out.extend(chunk)

    out_arr = np.frombuffer(bytes(out), dtype=np.int16)
    assert len(out_arr) == 24_000
    assert int(np.max(np.abs(out_arr))) <= 16_500
