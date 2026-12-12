"""本地独立 GPU TTS（CosyVoice2-0.5B / Qwen3-TTS，LOCAL_TTS_URL）适配器与动态节点隔离单测。"""

from __future__ import annotations

import json

import httpx
import pytest

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.infra.speech import (
    BUILTIN_LOCAL_TTS_VOICES,
    LocalQwenTtsAdapter,
    SpeechEmptyAudioError,
    SpeechProviderError,
    TtsRequest,
    get_builtin_local_tts_voice,
)
from app.modules.voice.schemas import PlaybackRequest
from app.modules.voice.service import VoiceService


@pytest.mark.asyncio
async def test_local_qwen_tts_adapter_streams_wav_with_bearer_token() -> None:
    captured: dict[str, object] = {}

    def handler(request: httpx.Request) -> httpx.Response:
        captured["url"] = str(request.url)
        captured["auth"] = request.headers.get("Authorization")
        captured["body"] = json.loads(request.content.decode("utf-8"))
        return httpx.Response(200, content=b"RIFF\x24\x00\x00\x00WAVEfmt ")

    adapter = LocalQwenTtsAdapter(
        base_url="http://127.0.0.1:19880/",
        speaker="serena",
        language="Chinese",
        instruct="自然温和",
        api_token="secret-token",
        transport=httpx.MockTransport(handler),
    )

    chunks = [chunk async for chunk in adapter.synthesize(TtsRequest(text="你好，测试本地音色"))]
    assert b"".join(chunks) == b"RIFF\x24\x00\x00\x00WAVEfmt "
    assert captured["url"] == "http://127.0.0.1:19880/v1/tts"
    assert captured["auth"] == "Bearer secret-token"
    assert captured["body"] == {
        "text": "你好，测试本地音色",
        "voice": "serena",
        "language": "Chinese",
        "format": "wav",
        "speed": 1.0,
        "instruct": "自然温和",
    }


@pytest.mark.asyncio
async def test_local_qwen_tts_adapter_raises_on_http_error_and_empty_body() -> None:
    error_adapter = LocalQwenTtsAdapter(
        base_url="http://127.0.0.1:19880",
        speaker="serena",
        transport=httpx.MockTransport(lambda _req: httpx.Response(503, text="CUDA OOM")),
    )
    with pytest.raises(SpeechProviderError, match="HTTP 503"):
        _ = [c async for c in error_adapter.synthesize(TtsRequest(text="测试失败"))]

    empty_adapter = LocalQwenTtsAdapter(
        base_url="http://127.0.0.1:19880",
        speaker="serena",
        transport=httpx.MockTransport(lambda _req: httpx.Response(200, content=b"")),
    )
    with pytest.raises(SpeechEmptyAudioError):
        _ = [c async for c in empty_adapter.synthesize(TtsRequest(text="测试空音频"))]


@pytest.mark.asyncio
async def test_voice_service_plan_gates_local_gpu_tts_without_fallback(monkeypatch: pytest.MonkeyPatch) -> None:
    service = VoiceService()
    target = PlaybackRequest(system_model_id="local:qwen3-tts:serena")

    # 节点未配置 LOCAL_TTS_URL 时直接报错，绝不静默降级到 Edge-TTS
    monkeypatch.setattr(settings.voice, "local_tts_url", "")
    with pytest.raises(ApplicationError) as exc_info:
        await service._resolve_tts_plan(1, target, "测试文本")
    assert exc_info.value.code == "VOICE_ENDPOINT_UNCONFIGURED"
    assert exc_info.value.status_code == 503

    # debian-g15 配置 LOCAL_TTS_URL 后仅返回单个 LocalQwenTtsAdapter（无降级备选），令牌复用 APP_SECRET_KEY
    monkeypatch.setattr(settings.voice, "local_tts_url", "http://127.0.0.1:19880")
    monkeypatch.setattr(settings.jwt, "secret_key", "tok-123")
    adapters, spoken = await service._resolve_tts_plan(1, target, None)
    assert len(adapters) == 1
    assert isinstance(adapters[0], LocalQwenTtsAdapter)
    assert adapters[0].name == "qwen3-tts:serena"
    serena = get_builtin_local_tts_voice("local:qwen3-tts:serena")
    assert serena is not None
    assert spoken == serena.preview_text
    assert [v.id for v in BUILTIN_LOCAL_TTS_VOICES] == [
        "local:cosyvoice2:my_voice",
        "local:cosyvoice2:my_voice_calm",
        "local:qwen3-tts:serena",
        "local:qwen3-tts:aiden",
        "local:qwen3-tts:ono_anna",
        "local:qwen3-tts:sohee",
    ]
    for removed in ("vivian", "uncle_fu", "dylan", "eric", "ryan"):
        assert get_builtin_local_tts_voice(f"local:qwen3-tts:{removed}") is None
