"""GPT-SoVITS 推理适配器单元测试：验证 trust_env=False、transport 注入与空音频流异常。"""

from __future__ import annotations

import json
from pathlib import Path

import httpx
import pytest

from app.infra.speech import (
    GptSovitsTtsAdapter,
    SpeechEmptyAudioError,
    TtsRequest,
    reset_gptsovits_endpoint_state,
)


def _create_gptsovits_voice_dir(base: Path) -> Path:
    voice_dir = base / "voice"
    (voice_dir / "v2Pro").mkdir(parents=True, exist_ok=True)
    (voice_dir / "refs").mkdir(parents=True, exist_ok=True)
    (voice_dir / "v2Pro" / "sample-e15.ckpt").write_bytes(b"ckpt-data")
    (voice_dir / "v2Pro" / "sample_e8.pth").write_bytes(b"pth-data")
    (voice_dir / "refs" / "ref.wav").write_bytes(b"RIFF\x24\x00\x00\x00WAVEfmt ")
    (voice_dir / "refs" / "ref.txt").write_text("你好，这是参考音频文本。", encoding="utf-8")
    return voice_dir


@pytest.mark.asyncio
async def test_gptsovits_adapter_streams_wav_with_transport_and_trust_env_false(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    reset_gptsovits_endpoint_state()
    voice_dir = _create_gptsovits_voice_dir(tmp_path)
    calls: list[tuple[str, str]] = []
    tts_payload: dict[str, object] = {}
    client_kwargs: dict[str, object] = {}

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append((request.method, request.url.path))
        assert request.headers.get("Authorization") == "Bearer test-token"
        if request.url.path in ("/set_gpt_weights", "/set_sovits_weights"):
            return httpx.Response(200, json={"message": "ok"})
        if request.url.path == "/tts":
            tts_payload.update(json.loads(request.content.decode("utf-8")))
            return httpx.Response(200, content=b"RIFF\x24\x00\x00\x00WAVEfmt ")
        return httpx.Response(404)

    transport = httpx.MockTransport(handler)
    real_async_client = httpx.AsyncClient

    def spy_async_client(*args, **kwargs):
        client_kwargs.update(kwargs)
        return real_async_client(*args, **kwargs)

    monkeypatch.setattr(httpx, "AsyncClient", spy_async_client)

    adapter = GptSovitsTtsAdapter(
        base_url="http://127.0.0.1:9880/",
        voice_dir=voice_dir,
        api_token="test-token",
        transport=transport,
    )

    chunks = [chunk async for chunk in adapter.synthesize(TtsRequest(text="测试语音合成", speed=1.1))]
    assert b"".join(chunks) == b"RIFF\x24\x00\x00\x00WAVEfmt "
    assert calls == [
        ("GET", "/set_gpt_weights"),
        ("GET", "/set_sovits_weights"),
        ("POST", "/tts"),
    ]
    assert client_kwargs.get("trust_env") is False
    assert client_kwargs.get("transport") is transport
    assert tts_payload["text"] == "测试语音合成"
    assert tts_payload["speed_factor"] == 1.1


@pytest.mark.asyncio
async def test_gptsovits_adapter_raises_empty_audio_error_on_empty_stream(tmp_path: Path) -> None:
    reset_gptsovits_endpoint_state()
    voice_dir = _create_gptsovits_voice_dir(tmp_path)

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path in ("/set_gpt_weights", "/set_sovits_weights"):
            return httpx.Response(200, json={"message": "ok"})
        if request.url.path == "/tts":
            return httpx.Response(200, content=b"")
        return httpx.Response(404)

    adapter = GptSovitsTtsAdapter(
        base_url="http://127.0.0.1:9880",
        voice_dir=voice_dir,
        transport=httpx.MockTransport(handler),
    )

    with pytest.raises(SpeechEmptyAudioError, match="GPT-SoVITS 未返回任何音频数据"):
        _ = [chunk async for chunk in adapter.synthesize(TtsRequest(text="空音频测试"))]
