"""LocalSpeechHttpClient、EndpointCircuitBreaker、ASR/TTS 注册表与 VoicePackageHandler.is_dir_ready 单测。"""

from __future__ import annotations

from collections.abc import AsyncGenerator
from pathlib import Path
import zipfile

import httpx
import pytest

from app.infra.speech import (
    LOCAL_GPTSOVITS_TTS_MODEL_ID,
    LOCAL_ONNX_TTS_MODEL_ID,
    VOICE_PACKAGE_REGISTRY,
    AsrProviderRegistry,
    EndpointCircuitBreaker,
    GptSovitsPackageHandler,
    LocalSpeechHttpClient,
    SherpaOnnxPackageHandler,
    SpeechEmptyAudioError,
    SpeechProviderError,
    TtsAdapterFactory,
    TtsRequest,
    collect_sensevoice_assets,
    get_or_build_sensevoice_zip,
    inspect_sensevoice_assets,
)


def test_endpoint_circuit_breaker_opens_cools_down_and_resets() -> None:
    now = [100.0]
    breaker = EndpointCircuitBreaker(
        failure_threshold=3,
        cooldown_seconds=20.0,
        clock=lambda: now[0],
    )
    endpoint = "http://127.0.0.1:19880/"

    assert breaker.is_open(endpoint) is False
    assert breaker.record_failure(endpoint) is False
    assert breaker.failure_count(endpoint) == 1
    assert breaker.is_open(endpoint) is False

    # 成功一次即清零连续失败计数
    breaker.record_success(endpoint)
    assert breaker.failure_count(endpoint) == 0

    assert breaker.record_failure(endpoint) is False
    assert breaker.record_failure(endpoint) is False
    assert breaker.record_failure(endpoint) is True
    assert breaker.is_open(endpoint) is True

    # 冷却期内保持打开
    now[0] = 119.9
    assert breaker.is_open(endpoint) is True

    # 超过冷却期后自动恢复半开
    now[0] = 120.0
    assert breaker.is_open(endpoint) is False

    # 手动 reset 清空状态
    assert breaker.record_failure(endpoint) is False
    breaker.reset(endpoint)
    assert breaker.failure_count(endpoint) == 0
    assert breaker.is_open(endpoint) is False


@pytest.mark.asyncio
async def test_local_speech_http_client_error_mapping_and_circuit_breaker() -> None:
    now = [0.0]
    breaker = EndpointCircuitBreaker(failure_threshold=2, cooldown_seconds=30.0, clock=lambda: now[0])
    calls = 0

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal calls
        calls += 1
        assert request.headers.get("Authorization") == "Bearer tok-xyz"
        if request.url.path == "/v1/bad":
            return httpx.Response(400, text="bad input")
        if request.url.path == "/v1/err":
            return httpx.Response(503, text="overloaded")
        if request.url.path == "/v1/timeout":
            raise httpx.ReadTimeout("slow")
        if request.url.path == "/v1/connect":
            raise httpx.ConnectError("refused")
        if request.url.path == "/v1/empty":
            return httpx.Response(200, content=b"")
        return httpx.Response(200, json={"text": "ok"})

    client = LocalSpeechHttpClient(
        base_url="http://127.0.0.1:19881",
        service_name="测试语音",
        api_token="tok-xyz",
        transport=httpx.MockTransport(handler),
        circuit_breaker=breaker,
    )

    # 4xx 不计入熔断
    with pytest.raises(SpeechProviderError, match="HTTP 400.*bad input"):
        await client.post_json("/v1/bad")
    assert breaker.failure_count("http://127.0.0.1:19881") == 0

    # 5xx 计入熔断（1/2）
    with pytest.raises(SpeechProviderError, match="HTTP 503.*overloaded"):
        await client.post_json("/v1/err")
    assert breaker.failure_count("http://127.0.0.1:19881") == 1
    assert client.is_available() is True

    # 超时计入熔断（2/2 -> 打开）
    with pytest.raises(SpeechProviderError, match="请求超时"):
        await client.post_json("/v1/timeout")
    assert client.is_available() is False

    # 熔断期间直接快速失败，不再发起底层 HTTP 请求
    calls_before = calls
    with pytest.raises(SpeechProviderError, match="服务暂不可达"):
        await client.post_json("/v1/ok")
    assert calls == calls_before

    # 冷却期结束后恢复，空音频流映射为 SpeechEmptyAudioError
    now[0] = 31.0
    assert client.is_available() is True
    with pytest.raises(SpeechEmptyAudioError, match="未返回任何音频数据"):
        _ = [chunk async for chunk in client.stream_post("/v1/empty", json={"text": "hi"})]

    # 共享异步上下文管理器复用客户端并可正常关闭
    async with client:
        data = await client.post_json("/v1/ok")
        assert data == {"text": "ok"}


@pytest.mark.asyncio
async def test_asr_provider_registry_and_tts_adapter_factory_exact_dispatch(tmp_path: Path) -> None:
    class _DummyAsr:
        name = "custom:asr"

        def is_available(self) -> bool:
            return True

        async def transcribe(self, audio: bytes, *, language: str | None = None) -> str:
            return f"decoded:{len(audio)}:{language or 'auto'}"

    class _DummyTts:
        name = "custom:tts"
        media_type = "audio/wav"

        def is_available(self) -> bool:
            return True

        async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
            yield request.text.encode("utf-8")

    asr_reg = AsrProviderRegistry()
    asr_reg.register("custom:asr", _DummyAsr)
    assert asr_reg.has("custom:asr") is True
    assert asr_reg.has("unknown:asr") is False
    assert asr_reg.resolve("unknown:asr") is None
    adapter = asr_reg.resolve("custom:asr")
    assert adapter is not None
    assert await adapter.transcribe(b"1234", language="zh") == "decoded:4:zh"

    tts_factory = TtsAdapterFactory()
    tts_factory.register_system_voice(
        "custom-sys",
        lambda mid: mid.startswith("custom:sys:"),
        lambda _mid, text: ([_DummyTts()], text or "preview"),
    )
    tts_factory.register_self_owned(
        "custom:self",
        lambda _dir, text: ([_DummyTts()], text or "self-preview"),
    )

    assert tts_factory.resolve_system_voice("other:sys:1", "hi") is None
    sys_resolved = tts_factory.resolve_system_voice("custom:sys:1", None)
    assert sys_resolved is not None
    assert len(sys_resolved[0]) == 1 and sys_resolved[1] == "preview"

    assert tts_factory.resolve_self_owned("other:self", tmp_path, "hi") is None
    self_resolved = tts_factory.resolve_self_owned("custom:self", tmp_path, "hello")
    assert self_resolved is not None
    assert len(self_resolved[0]) == 1 and self_resolved[1] == "hello"


def test_voice_package_handlers_is_dir_ready_and_sensevoice_archive_helpers(tmp_path: Path) -> None:
    onnx_dir = tmp_path / "onnx_voice"
    onnx_dir.mkdir()
    assert SherpaOnnxPackageHandler().is_dir_ready(onnx_dir) is False
    assert VOICE_PACKAGE_REGISTRY.is_dir_ready(LOCAL_ONNX_TTS_MODEL_ID, onnx_dir) is False
    (onnx_dir / "voice.onnx").write_bytes(b"onnx")
    (onnx_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    assert SherpaOnnxPackageHandler().is_dir_ready(onnx_dir) is True
    assert VOICE_PACKAGE_REGISTRY.is_dir_ready(LOCAL_ONNX_TTS_MODEL_ID, onnx_dir) is True

    gs_dir = tmp_path / "gs_voice"
    gs_dir.mkdir()
    assert GptSovitsPackageHandler().is_dir_ready(gs_dir) is False
    assert VOICE_PACKAGE_REGISTRY.is_dir_ready(LOCAL_GPTSOVITS_TTS_MODEL_ID, gs_dir) is False
    (gs_dir / "v2.ckpt").write_bytes(b"ckpt")
    (gs_dir / "v2.pth").write_bytes(b"pth")
    assert GptSovitsPackageHandler().is_dir_ready(gs_dir) is True
    assert VOICE_PACKAGE_REGISTRY.is_dir_ready(LOCAL_GPTSOVITS_TTS_MODEL_ID, gs_dir) is True

    sv_dir = tmp_path / "sensevoice"
    sv_dir.mkdir()
    (sv_dir / "model.int8.onnx").write_bytes(b"sv-onnx")
    (sv_dir / "tokens.txt").write_text("0 <blk>\n", encoding="utf-8")
    assets = collect_sensevoice_assets(sv_dir)
    assert [p.name for p in assets] == ["model.int8.onnx", "tokens.txt"]
    info = inspect_sensevoice_assets(sv_dir)
    assert info["ready"] is True
    assert info["size_bytes"] == len(b"sv-onnx") + len(b"0 <blk>\n")

    archive = get_or_build_sensevoice_zip(assets, cache_dir=tmp_path / "zip_cache")
    assert archive.is_file()
    with zipfile.ZipFile(archive, "r") as zf:
        assert set(zf.namelist()) == {"model.int8.onnx", "tokens.txt"}
