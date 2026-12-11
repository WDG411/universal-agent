import base64
import io
import json
import wave

import httpx
import pytest
from websockets.asyncio.server import ServerConnection, serve

from app.core.config import settings
from app.infra.speech import DashScopeSpeech, SpeechInputError, SpeechProviderError
from app.infra.speech import dashscope

pytestmark = pytest.mark.asyncio


@pytest.fixture(autouse=True)
def _allow_local_ws(monkeypatch):
    # 本地 mock WebSocket 服务端监听 127.0.0.1，需放行调试模式下的回环地址校验。
    monkeypatch.setattr(settings.app, "debug", True)


def _wav(pcm: bytes, *, sample_rate: int = 16_000) -> bytes:
    data = io.BytesIO()
    with wave.open(data, "wb") as stream:
        stream.setparams((1, 2, sample_rate, 0, "NONE", "not compressed"))
        stream.writeframes(pcm)
    return data.getvalue()


async def _event(socket: ServerConnection, task_id: str, name: str, payload: dict | None = None) -> None:
    await socket.send(json.dumps({"header": {"task_id": task_id, "event": name}, "payload": payload or {}}))


async def test_transcribe_sends_pcm_and_uses_only_final_sentences():
    pcm = b"\x07\x00" * 7_000
    frame_sizes: list[int] = []

    async def provider(socket: ServerConnection) -> None:
        assert socket.request.path == "/api-ws/v1/inference"
        assert socket.request.headers["Authorization"] == "Bearer test-key"
        request = json.loads(await socket.recv())
        assert request["header"]["action"] == "run-task"
        assert request["payload"]["parameters"] == {"format": "pcm", "sample_rate": 16_000}
        task_id = request["header"]["task_id"]
        await _event(socket, task_id, "task-started")
        received = bytearray()
        while isinstance(frame := await socket.recv(), bytes):
            frame_sizes.append(len(frame))
            received.extend(frame)
        assert received == pcm
        assert json.loads(frame)["header"]["action"] == "finish-task"
        for sentence in (
            {"text": "你", "sentence_end": False},
            {"text": "你好。", "sentence_end": True},
            {"text": "心跳", "heartbeat": True, "sentence_end": True},
            {"text": "再见。", "sentence_end": True},
        ):
            await _event(socket, task_id, "result-generated", {"output": {"sentence": sentence}})
        await _event(socket, task_id, "task-finished")

    async with serve(provider, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        adapter = DashScopeSpeech(base_url=f"http://127.0.0.1:{port}/compatible-mode/v1", api_key="test-key")
        assert await adapter.transcribe("paraformer-realtime-v2", _wav(pcm)) == "你好。 再见。"
    assert frame_sizes == [12_800, 1_200]


async def test_synthesize_returns_only_binary_frames():
    async def provider(socket: ServerConnection) -> None:
        start = json.loads(await socket.recv())
        task_id = start["header"]["task_id"]
        assert start["payload"]["model"] == "cosyvoice-v3.5-flash"
        assert start["payload"]["parameters"]["voice"] == "private-voice"
        assert start["payload"]["parameters"]["format"] == "mp3"
        await _event(socket, task_id, "task-started")
        continuation = json.loads(await socket.recv())
        assert continuation["header"]["action"] == "continue-task"
        assert continuation["payload"]["input"]["text"] == "最终回答"
        assert json.loads(await socket.recv())["header"]["action"] == "finish-task"
        await _event(socket, task_id, "result-generated")
        await socket.send(b"first chunk")
        await socket.send(b"second chunk")
        await _event(socket, task_id, "task-finished")

    async with serve(provider, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        adapter = DashScopeSpeech(base_url=f"http://127.0.0.1:{port}", api_key="test-key")
        chunks = [chunk async for chunk in adapter.synthesize("cosyvoice-v3.5-flash", "private-voice", "最终回答")]
    assert chunks == [b"first chunk", b"second chunk"]


@pytest.mark.parametrize("model", ["paraformer-realtime-8k-v2", "fun-asr-flash-8k-realtime"])
async def test_8khz_models_receive_resampled_pcm(model):
    async def provider(socket: ServerConnection) -> None:
        start = json.loads(await socket.recv())
        task_id = start["header"]["task_id"]
        assert start["payload"]["model"] == model
        assert start["payload"]["parameters"] == {"format": "pcm", "sample_rate": 8_000}
        await _event(socket, task_id, "task-started")
        assert await socket.recv() == b"\x07\x00" * 5
        assert json.loads(await socket.recv())["header"]["action"] == "finish-task"
        await _event(socket, task_id, "task-finished")

    async with serve(provider, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        adapter = DashScopeSpeech(base_url=f"http://127.0.0.1:{port}", api_key="test-key")
        assert await adapter.transcribe(model, _wav(b"\x07\x00" * 9)) == ""


@pytest.mark.parametrize("model", ["qwen-audio-3.1-asr-flash", "fun-asr-flash-2026-06-15", "qwen3-asr-flash"])
async def test_http_asr_transcribes_the_recording_in_one_request(monkeypatch, model):
    audio = _wav(b"\x03\x00" * 16_000)
    compatible = model == "qwen3-asr-flash"

    def handler(request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == "Bearer test-key"
        body = json.loads(request.content)
        assert body["model"] == model
        if compatible:
            assert request.url.path == "/proxy/compatible-mode/v1/chat/completions"
            assert body["stream"] is False
            messages = body["messages"]
            response = {"choices": [{"message": {"content": " 最终转写 "}}]}
        else:
            assert request.url.path == "/proxy/api/v1/services/aigc/multimodal-generation/generation"
            assert body["parameters"] == {"format": "wav", "sample_rate": "16000"}
            messages = body["input"]["messages"]
            response = {"output": {"text": " 最终转写 ", "sentence": {"text": "最后一句"}}}
        assert messages == [{"role": "user", "content": [{
            "type": "input_audio", "input_audio": {"data": "data:audio/wav;base64," + base64.b64encode(audio).decode()},
        }]}]
        return httpx.Response(200, json=response)

    client_class = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kwargs: client_class(**{**kwargs, 'transport': httpx.MockTransport(handler)}))
    adapter = DashScopeSpeech(base_url="https://bailian.test/proxy/compatible-mode/v1", api_key="test-key")
    assert await adapter.transcribe(model, audio) == "最终转写"


async def test_sambert_sends_the_whole_text_without_a_private_voice():
    async def provider(socket: ServerConnection) -> None:
        start = json.loads(await socket.recv())
        assert start["header"]["action"] == "run-task"
        assert start["header"]["streaming"] == "out"
        task_id = start["header"]["task_id"]
        assert start["payload"]["input"] == {"text": "Hello"}
        assert start["payload"]["model"] == "sambert-beth-v1"
        assert start["payload"]["parameters"] == {
            "text_type": "PlainText",
            "format": "mp3",
            "sample_rate": 16_000,
            "rate": 1.0,
        }
        await _event(socket, task_id, "task-started")
        await socket.send(b"audio")
        await _event(socket, task_id, "task-finished")
        await socket.wait_closed()
        assert [message async for message in socket] == []

    async with serve(provider, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        adapter = DashScopeSpeech(base_url=f"http://127.0.0.1:{port}", api_key="test-key")
        assert [chunk async for chunk in adapter.synthesize("sambert-beth-v1", None, "Hello")] == [b"audio"]
        with pytest.raises(SpeechInputError):
            await adapter.enroll("sambert-beth-v1", b"")



async def test_enrollment_binds_target_model_and_deletion_is_retryable(monkeypatch):
    pcm = b"\x08\x00" * (16_000 * 10)
    actions: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        assert str(request.url) == "https://example.test/api/v1/services/audio/tts/customization"
        assert request.headers["Authorization"] == "Bearer test-key"
        body = json.loads(request.content)
        assert body["model"] == "voice-enrollment"
        payload = body["input"]
        action = payload["action"]
        actions.append(action)
        if action == "create_voice":
            assert payload["target_model"] == "cosyvoice-v3.5-flash"
            assert len(payload["prefix"]) == 10 and payload["prefix"].isalnum()
            media_type, wav = payload["audio"].split(",", maxsplit=1)
            assert media_type == "data:audio/wav;base64"
            assert base64.b64decode(wav) == _wav(pcm)
            return httpx.Response(200, json={"output": {"voice_id": "private-voice"}})
        assert payload["voice_id"] == "private-voice"
        if action == "query_voice":
            return httpx.Response(200, json={"output": {"status": "OK"}})
        return httpx.Response(400, json={"code": "BadRequest.ResourceNotExist"})

    client_class = httpx.AsyncClient

    def make_client(**kwargs):
        kwargs["transport"] = httpx.MockTransport(handler)
        return client_class(**kwargs)

    monkeypatch.setattr(httpx, "AsyncClient", make_client)
    adapter = DashScopeSpeech(base_url="https://example.test/compatible-mode/v1", api_key="test-key")
    voice = await adapter.enroll("cosyvoice-v3.5-flash", _wav(pcm))
    assert voice == "private-voice"
    assert await adapter.voice_status(voice) == "ready"
    await adapter.delete_voice(voice)
    assert actions == ["create_voice", "query_voice", "delete_voice"]


async def test_enrollment_recovers_exact_voice_after_lost_create_response(monkeypatch):
    model = "cosyvoice-v3.5-flash"
    prefix = ""
    actions: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal prefix
        payload = json.loads(request.content)["input"]
        action = payload["action"]
        actions.append(action)
        if action == "create_voice":
            prefix = payload["prefix"]
            assert request.extensions["timeout"]["write"] == 45
            raise httpx.ReadTimeout("the server may have created a voice", request=request)
        if action == "list_voice":
            assert payload["prefix"] == prefix
            if actions.count(action) == 1:
                return httpx.Response(200, json={"output": {"voice_list": []}})
            return httpx.Response(200, json={"output": {"voice_list": [
                {"voice_id": f"{model}-{prefix}-right", "target_model": model},
                {"voice_id": f"{model}-{prefix}extended-wrong", "target_model": model},
                {"voice_id": f"{model}-{prefix}-mismatched", "target_model": "cosyvoice-v3-plus"},
            ]}})
        assert action == "query_voice"
        assert payload["voice_id"] == f"{model}-{prefix}-right"
        return httpx.Response(200, json={"output": {"target_model": model, "status": "DEPLOYING"}})

    client_class = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kwargs: client_class(**{**kwargs, 'transport': httpx.MockTransport(handler)}))
    monkeypatch.setattr(dashscope, "_VOICE_RECOVERY_DELAYS", (0, 0))
    adapter = DashScopeSpeech(base_url="https://example.test", api_key="test-key")
    assert await adapter.enroll(model, _wav(b"\x00\x00" * 160_000)) == f"{model}-{prefix}-right"
    assert actions == ["create_voice", "list_voice", "list_voice", "query_voice"]


async def test_enrollment_with_multiple_exact_matches_does_not_guess_or_recreate(monkeypatch):
    model = "cosyvoice-v3.5-flash"
    actions: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        payload = json.loads(request.content)["input"]
        action = payload["action"]
        actions.append(action)
        if action == "create_voice":
            return httpx.Response(502)
        assert action == "list_voice"
        full_prefix = f"{model}-{payload['prefix']}-"
        return httpx.Response(200, json={"output": {"voice_list": [
            {"voice_id": f"{full_prefix}first", "target_model": model},
            {"voice_id": f"{full_prefix}second", "target_model": model},
        ]}})

    client_class = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kwargs: client_class(**{**kwargs, 'transport': httpx.MockTransport(handler)}))
    adapter = DashScopeSpeech(base_url="https://example.test", api_key="test-key")
    with pytest.raises(SpeechProviderError, match="暂未确认"):
        await adapter.enroll(model, _wav(b"\x00\x00" * 160_000))
    assert actions == ["create_voice", "list_voice"]


async def test_enrollment_quota_rejection_does_not_recover_or_recreate(monkeypatch):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(json.loads(request.content)["input"]["action"])
        return httpx.Response(403, json={"code": "AllocationQuota.FreeTierOnly"})

    client_class = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kwargs: client_class(**{**kwargs, 'transport': httpx.MockTransport(handler)}))
    adapter = DashScopeSpeech(base_url="https://example.test", api_key="test-key")
    with pytest.raises(SpeechProviderError, match="免费额度"):
        await adapter.enroll("cosyvoice-v3.5-flash", _wav(b"\x00\x00" * 160_000))
    assert calls == ["create_voice"]


async def test_rejects_wrong_rate_short_enrollment_and_truncated_frames():
    adapter = DashScopeSpeech(base_url="https://example.test", api_key="test-key")
    with pytest.raises(SpeechInputError, match="16 kHz"):
        await adapter.transcribe("paraformer-realtime-v2", _wav(b"\x00\x00", sample_rate=8_000))
    with pytest.raises(SpeechInputError, match="10 至 60 秒"):
        await adapter.enroll("cosyvoice-v3.5-flash", _wav(b"\x00\x00"))
    wav = bytearray(_wav(b"\x00\x00" * 10))
    wav[40:44] = (24).to_bytes(4, "little")
    with pytest.raises(SpeechInputError, match="数据不完整"):
        await adapter.transcribe("paraformer-realtime-v2", bytes(wav))


async def test_websocket_task_failure_reports_quota_without_raw_provider_content():
    async def provider(socket: ServerConnection) -> None:
        request = json.loads(await socket.recv())
        await socket.send(json.dumps({"header": {
            "task_id": request["header"]["task_id"],
            "event": "task-failed",
            "error_code": "AllocationQuota.FreeTierOnly",
            "error_message": "internal upstream details",
        }}))

    async with serve(provider, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        adapter = DashScopeSpeech(base_url=f"http://127.0.0.1:{port}", api_key="test-key")
        with pytest.raises(SpeechProviderError, match="免费额度") as failure:
            await adapter.transcribe("paraformer-realtime-v2", _wav(b"\x00\x00"))
        assert "internal upstream" not in str(failure.value)


async def test_qwen_audio_tts_models_registered_in_speech_catalog():
    from app.infra.speech import SUPPORTED_TTS_MODELS, get_tts_spec

    assert {"qwen-audio-3.1-tts-flash", "qwen-audio-3.1-tts-plus"}.issubset(SUPPORTED_TTS_MODELS)
    assert "qwen-audio-3.1-tts-next" not in SUPPORTED_TTS_MODELS
    assert get_tts_spec("qwen-audio-3.1-tts-plus").family == "qwen-audio-tts"
    assert get_tts_spec("qwen-audio-3.1-tts-flash").family == "qwen-audio-tts"


@pytest.mark.parametrize("model", ["qwen-audio-3.1-tts-flash", "qwen-audio-3.1-tts-plus"])
async def test_qwen_audio_tts_synthesizes_and_enrolls_via_registry_strategy(monkeypatch, model: str):
    async def provider(socket: ServerConnection) -> None:
        start = json.loads(await socket.recv())
        task_id = start["header"]["task_id"]
        assert start["payload"]["model"] == model
        assert start["payload"]["function"] == "SpeechSynthesizer"
        assert start["payload"]["parameters"]["voice"] == "qwen-cloned-voice"
        await _event(socket, task_id, "task-started")
        await socket.recv()
        await socket.recv()
        await socket.send(b"qwen-mp3-chunk")
        await _event(socket, task_id, "task-finished")

    async with serve(provider, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        adapter = DashScopeSpeech(base_url=f"http://127.0.0.1:{port}", api_key="test-key")
        chunks = [chunk async for chunk in adapter.synthesize(model, "qwen-cloned-voice", "你好千问")]
    assert chunks == [b"qwen-mp3-chunk"]

    def handler(request: httpx.Request) -> httpx.Response:
        body = json.loads(request.content)
        assert body["input"]["target_model"] == model
        return httpx.Response(200, json={"output": {"voice_id": f"{model}-voice"}})

    client_class = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kwargs: client_class(**{**kwargs, 'transport': httpx.MockTransport(handler)}))
    adapter = DashScopeSpeech(base_url="https://example.test", api_key="test-key")
    assert await adapter.enroll(model, _wav(b"\x01\x00" * (16_000 * 10))) == f"{model}-voice"
