# 验证本地 GPU Qwen3-ASR-0.6B 适配器与 VoiceService 路由：multipart 上传、Bearer 鉴权、错误透传、未配置 503 拦截（禁止静默回退 SenseVoice）及配置列表暴露。

from contextlib import asynccontextmanager
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import httpx
import pytest

from app.core.exceptions import ApplicationError
from app.infra.speech import (
    LOCAL_ASR_QWEN3_ID,
    LOCAL_ASR_QWEN3_LABEL,
    LOCAL_ASR_SENSEVOICE_ID,
    LocalQwenAsrAdapter,
    SpeechInputError,
    SpeechProviderError,
)
from app.modules.voice import service


@pytest.mark.asyncio
async def test_local_qwen_asr_adapter_sends_multipart_wav_and_bearer_token():
    captured: dict[str, object] = {}

    def handler(request: httpx.Request) -> httpx.Response:
        captured["method"] = request.method
        captured["url"] = str(request.url)
        captured["auth"] = request.headers.get("authorization")
        captured["content_type"] = request.headers.get("content-type", "")
        captured["body"] = request.read()
        return httpx.Response(200, json={"text": " 你好，这是 Qwen3-ASR 识别结果 ", "language": "Chinese"})

    adapter = LocalQwenAsrAdapter(
        base_url="http://127.0.0.1:19881/",
        api_token="secret-token-123",
        transport=httpx.MockTransport(handler),
    )
    assert adapter.is_available() is True

    text = await adapter.transcribe(b"RIFFfakewav", language="Chinese")
    assert text == "你好，这是 Qwen3-ASR 识别结果"
    assert captured["method"] == "POST"
    assert captured["url"] == "http://127.0.0.1:19881/v1/asr"
    assert captured["auth"] == "Bearer secret-token-123"
    assert "multipart/form-data" in str(captured["content_type"])
    assert b"RIFFfakewav" in bytes(captured["body"])
    assert b"Chinese" in bytes(captured["body"])


@pytest.mark.asyncio
async def test_local_qwen_asr_adapter_error_handling():
    adapter_empty = LocalQwenAsrAdapter(base_url="http://127.0.0.1:19881")
    with pytest.raises(SpeechInputError, match="音频内容为空"):
        await adapter_empty.transcribe(b"")

    adapter_500 = LocalQwenAsrAdapter(
        base_url="http://127.0.0.1:19881",
        transport=httpx.MockTransport(lambda _req: httpx.Response(500, text="CUDA OOM")),
    )
    with pytest.raises(SpeechProviderError, match="HTTP 500.*CUDA OOM"):
        await adapter_500.transcribe(b"RIFFwav")

    def raise_timeout(_req: httpx.Request) -> httpx.Response:
        raise httpx.ReadTimeout("timed out")

    adapter_timeout = LocalQwenAsrAdapter(
        base_url="http://127.0.0.1:19881",
        transport=httpx.MockTransport(raise_timeout),
    )
    with pytest.raises(SpeechProviderError, match="请求超时"):
        await adapter_timeout.transcribe(b"RIFFwav")


@pytest.mark.asyncio
async def test_voice_config_exposes_qwen3_asr_first_when_configured_and_hides_when_empty(monkeypatch):
    session = SimpleNamespace()
    catalog = SimpleNamespace(list_speech_models=AsyncMock(return_value=[]))
    repo = SimpleNamespace(list_owned=AsyncMock(return_value=[]))

    @asynccontextmanager
    async def open_session():
        yield session

    monkeypatch.setattr(service, "open_session", open_session)
    monkeypatch.setattr(service, "ModelCatalogService", Mock(return_value=catalog))
    monkeypatch.setattr(service, "VoiceProfileRepository", Mock(return_value=repo))
    monkeypatch.setattr(service.settings.voice, "local_tts_url", "")

    monkeypatch.setattr(service.settings.voice, "local_asr_url", "http://127.0.0.1:19881")
    cfg = await service.VoiceService().config(user_id=7)
    assert [m.id for m in cfg.asr_models[:2]] == [LOCAL_ASR_QWEN3_ID, LOCAL_ASR_SENSEVOICE_ID]
    assert cfg.asr_models[0].label == LOCAL_ASR_QWEN3_LABEL
    assert cfg.asr_models[0].is_free is True

    monkeypatch.setattr(service.settings.voice, "local_asr_url", "")
    cfg_hidden = await service.VoiceService().config(user_id=7)
    assert [m.id for m in cfg_hidden.asr_models] == [LOCAL_ASR_SENSEVOICE_ID]


@pytest.mark.asyncio
async def test_voice_service_transcribe_routes_qwen3_asr_without_sensevoice_fallback(monkeypatch):
    sensevoice_mock = AsyncMock(side_effect=AssertionError("Qwen3-ASR 禁止静默回退到 SenseVoiceSmall"))
    qwen_mock = AsyncMock(return_value="本地 GPU 识别文本")
    monkeypatch.setattr(service, "transcribe_local_sensevoice", sensevoice_mock)
    monkeypatch.setattr(service, "transcribe_local_qwen_asr", qwen_mock)

    svc = service.VoiceService()

    # 未配置 LOCAL_ASR_URL 时必须直接返回 503，绝不静默回退
    monkeypatch.setattr(service.settings.voice, "local_asr_url", "")
    with pytest.raises(ApplicationError) as exc_info:
        await svc.transcribe(1, LOCAL_ASR_QWEN3_ID, b"RIFFwav")
    assert exc_info.value.status_code == 503
    assert exc_info.value.code == "VOICE_ENDPOINT_UNCONFIGURED"
    sensevoice_mock.assert_not_awaited()
    qwen_mock.assert_not_awaited()

    # 配置后走本地 Qwen3-ASR 并透传 app_secret
    monkeypatch.setattr(service.settings.voice, "local_asr_url", "http://127.0.0.1:19881/")
    result = await svc.transcribe(1, LOCAL_ASR_QWEN3_ID, b"RIFFwav")
    assert result.text == "本地 GPU 识别文本"
    qwen_mock.assert_awaited_once()
    args, kwargs = qwen_mock.call_args
    assert args == ("http://127.0.0.1:19881", b"RIFFwav")
    assert kwargs["api_token"] == service.settings.app_secret
    sensevoice_mock.assert_not_awaited()
