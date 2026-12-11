"""Debian 纯 CPU 语音音色与低延迟流式合成升级回归测试。"""

from __future__ import annotations

import io
from pathlib import Path
import struct
from types import SimpleNamespace
import wave

import numpy as np
import pytest

from app.core.config import settings
from app.infra.speech import (
    BUILTIN_EDGE_VOICES,
    BUILTIN_KOKORO_VOICES,
    EdgeTtsAdapter,
    KokoroSystemTtsAdapter,
    PCM_MIN_EMIT_BYTES,
    StreamingPcmDecoder,
    get_builtin_edge_voice,
    get_builtin_kokoro_voice,
    is_kokoro_ready,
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
        OfflineTtsKokoroModelConfig=lambda **kwargs: ("kokoro_cfg", kwargs),
        OfflineTtsMatchaModelConfig=lambda **kwargs: ("matcha_cfg", kwargs),
        OfflineTtsVitsModelConfig=lambda **kwargs: ("vits_cfg", kwargs),
        OfflineTtsModelConfig=lambda **kwargs: ("model_cfg", kwargs),
        OfflineTtsConfig=lambda **kwargs: ("tts_cfg", kwargs),
    )


def test_build_sherpa_tts_config_auto_detects_kokoro_and_prefers_fp32(tmp_path: Path) -> None:
    (tmp_path / "model.onnx").write_bytes(b"fp32")
    (tmp_path / "model.int8.onnx").write_bytes(b"int8")
    (tmp_path / "voices.bin").write_bytes(b"voices")
    (tmp_path / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    (tmp_path / "lexicon-us-en.txt").write_text("hi h aɪ\n", encoding="utf-8")
    (tmp_path / "lexicon-zh.txt").write_text("你好 n i3 h ao3\n", encoding="utf-8")
    (tmp_path / "date-zh.fst").write_bytes(b"fst")
    (tmp_path / "number-zh.fst").write_bytes(b"fst")
    (tmp_path / "espeak-ng-data").mkdir()
    (tmp_path / "dict").mkdir()

    assert is_kokoro_ready(tmp_path) is True
    tts_cfg, engine_kind, primary_onnx = _build_sherpa_tts_config(_fake_sherpa_module(), tmp_path, num_threads=4)
    assert engine_kind == "kokoro"
    assert primary_onnx.name == "model.onnx"

    _, cfg_kwargs = tts_cfg
    assert "date-zh.fst" in cfg_kwargs["rule_fsts"]
    assert "number-zh.fst" in cfg_kwargs["rule_fsts"]
    _, model_kwargs = cfg_kwargs["model"]
    assert model_kwargs["num_threads"] == 4
    _, kokoro_kwargs = model_kwargs["kokoro"]
    assert kokoro_kwargs["model"].endswith("model.onnx")
    assert kokoro_kwargs["voices"].endswith("voices.bin")
    assert "lexicon-us-en.txt" in kokoro_kwargs["lexicon"]
    assert "lexicon-zh.txt" in kokoro_kwargs["lexicon"]
    assert kokoro_kwargs["dict_dir"].endswith("dict")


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
async def test_voice_service_resolves_kokoro_and_edge_fallback_chain(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    assert len(BUILTIN_KOKORO_VOICES) >= 5
    assert get_builtin_kokoro_voice("local:kokoro:zf_001") is not None
    assert get_builtin_edge_voice("local:edge-tts:zh-TW-HsiaoChenNeural") is not None
    assert len(BUILTIN_EDGE_VOICES) >= 9

    svc = VoiceService()
    kokoro_dir = tmp_path / "kokoro"
    kokoro_dir.mkdir()
    monkeypatch.setattr(settings.voice, "kokoro_model_dir", str(kokoro_dir))

    # 1. Kokoro 未就绪时，Edge 不挂载 Kokoro 降级；直接选 Kokoro 仍返回 KokoroSystemTtsAdapter（触发后台下载提示）
    edge_adapters, _ = await svc._resolve_tts_plan(
        1,
        PlaybackRequest(system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural", text="你好"),
        "你好",
    )
    assert len(edge_adapters) == 1
    assert isinstance(edge_adapters[0], EdgeTtsAdapter)

    kokoro_adapters, _ = await svc._resolve_tts_plan(
        1,
        PlaybackRequest(system_model_id="local:kokoro:zf_001", text="你好"),
        "你好",
    )
    assert len(kokoro_adapters) == 1
    assert isinstance(kokoro_adapters[0], KokoroSystemTtsAdapter)

    # 2. Kokoro 就绪后，Edge 音色自动挂载 Kokoro 作为降级链第二顺位
    (kokoro_dir / "model.onnx").write_bytes(b"fp32")
    (kokoro_dir / "voices.bin").write_bytes(b"voices")
    (kokoro_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    assert is_kokoro_ready(kokoro_dir) is True

    edge_with_fallback, _ = await svc._resolve_tts_plan(
        1,
        PlaybackRequest(system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural", text="你好"),
        "你好",
    )
    assert len(edge_with_fallback) == 2
    assert isinstance(edge_with_fallback[0], EdgeTtsAdapter)
    assert isinstance(edge_with_fallback[1], KokoroSystemTtsAdapter)
