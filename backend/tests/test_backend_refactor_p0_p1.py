"""P0 + P1 后端架构重构与业务审核锁优化专项单元测试（全离线、零外部依赖）。"""

from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
import io
import os
from pathlib import Path
import threading
import time
from types import SimpleNamespace
from unittest.mock import AsyncMock, MagicMock
from uuid import uuid4
import wave

import httpx
import numpy as np
import pytest

from app.core import config as config_mod
from app.core.config import clear_merged_env_cache, load_merged_env, settings
from app.infra.speech.http_client import (
    EndpointCircuitBreaker,
    LocalSpeechHttpClient,
    close_shared_speech_http_clients,
    reset_shared_speech_http_clients,
)
from app.infra.speech.package_registry import (
    clear_gptsovits_asset_cache,
    find_gptsovits_voice_assets,
    is_gptsovits_dir_ready,
)
from app.infra.speech.providers.base import TtsRequest
from app.infra.speech.providers.gptsovits import (
    GptSovitsTtsAdapter,
    reset_gptsovits_endpoint_state,
)
from app.infra.speech.providers.sherpa_onnx import _decode_wav_mono_float32
from app.modules.models import bailian_service
from app.modules.runs import compliance_coordinator as compliance_mod
from app.modules.runs.compliance_coordinator import (
    PostReplyComplianceCoordinator,
    should_skip_post_reply_review,
)
from app.modules.runs.concurrency import InMemoryRunGateBackend, RunGate
from app.modules.runs.engine.model_strategies import ModelReviewStrategy
from app.modules.runs.engine.schemas import ReviewDecision
from app.modules.runs.engine.stream import RunExecutionSummary, _INTERNAL_MODEL_NODES
from app.modules.voice.pipeline import (
    ClauseSplitter,
    FastSentenceSplitter,
    StandardSentenceSplitter,
    VoiceTurnPipeline,
    WebRtcClauseSplitter,
    WebRtcStreamingPipeline,
)
from app.modules.voice.webrtc_pipeline import (
    WebRtcClauseSplitter as CompatWebRtcClauseSplitter,
    WebRtcStreamingPipeline as CompatWebRtcStreamingPipeline,
)
from app.modules.voice.webrtc_session import LiveKitRoomSession


def test_bailian_service_logger_defined_and_accepts_structured_kwargs() -> None:
    """Item 1: bailian_service 必须定义模块级 logger 且支持结构化关键字参数，避免 NameError。"""
    assert hasattr(bailian_service, "logger")
    bailian_service.logger.debug("bailian logger smoke", error="ok")


@pytest.mark.asyncio
async def test_gptsovits_endpoint_lock_released_during_streaming_tts(tmp_path: Path) -> None:
    """Item 2: 端点锁仅保护权重切换，流式 /tts 期间必须释放以允许并发合成。"""
    reset_gptsovits_endpoint_state()
    clear_gptsovits_asset_cache()
    (tmp_path / "model.ckpt").write_bytes(b"ckpt")
    (tmp_path / "model.pth").write_bytes(b"pth")

    both_in_tts = asyncio.Event()
    active_tts = 0
    max_concurrent_tts = 0
    weight_calls: list[str] = []

    class ConcurrentStream(httpx.AsyncByteStream):
        async def __aiter__(self):
            nonlocal active_tts, max_concurrent_tts
            active_tts += 1
            max_concurrent_tts = max(max_concurrent_tts, active_tts)
            if active_tts >= 2:
                both_in_tts.set()
            try:
                await asyncio.wait_for(both_in_tts.wait(), timeout=2.0)
                yield b"RIFF\x24\x00\x00\x00WAVEfmt "
                yield b"\x00\x00\x00\x00"
            finally:
                active_tts -= 1

    async def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path in ("/set_gpt_weights", "/set_sovits_weights"):
            weight_calls.append(request.url.path)
            return httpx.Response(200, json={"message": "ok"})
        if request.url.path == "/tts":
            return httpx.Response(200, stream=ConcurrentStream())
        return httpx.Response(404)

    adapter = GptSovitsTtsAdapter(
        base_url="http://gptsovits.local:9880",
        voice_dir=tmp_path,
        transport=httpx.MockTransport(handler),
        circuit_breaker=EndpointCircuitBreaker(failure_threshold=2, cooldown_seconds=5.0),
    )

    async def _collect(text: str) -> bytes:
        chunks = [c async for c in adapter.synthesize(TtsRequest(text=text))]
        return b"".join(chunks)

    res1, res2 = await asyncio.gather(_collect("第一句测试"), _collect("第二句测试"))
    assert res1 and res2
    assert max_concurrent_tts == 2
    assert weight_calls == ["/set_gpt_weights", "/set_sovits_weights"]
    reset_gptsovits_endpoint_state()


@pytest.mark.asyncio
async def test_run_gate_heartbeat_marks_lost_on_unexpected_error_and_isolates_release() -> None:
    """Item 5: 心跳遇到非 RedisError 立即标记租约失效；release 失败不覆盖主异常。"""

    class FaultyBackend(InMemoryRunGateBackend):
        async def renew(self, thread_id, token, ttl_seconds):
            raise RuntimeError("unexpected serializer failure")

        async def release(self, thread_id, token):
            raise RuntimeError("release boom")

    gate = RunGate(backend=FaultyBackend(), ttl_seconds=1.0, renew_interval_seconds=0.02)
    thread_id = uuid4()

    with pytest.raises(ValueError, match="primary failure"):
        async with gate.reserve(thread_id) as lease:
            await asyncio.wait_for(lease.lost.wait(), timeout=1.0)
            assert lease.reason is not None and "RuntimeError" in lease.reason
            raise ValueError("primary failure")


@pytest.mark.asyncio
async def test_shared_speech_http_client_pool_reuse_and_close() -> None:
    """Item 6: 按 base_url 复用进程级 httpx.AsyncClient，且支持关闭与重置。"""
    reset_shared_speech_http_clients()
    c1 = LocalSpeechHttpClient(base_url="http://127.0.0.1:9880", service_name="GPT-SoVITS")
    c2 = LocalSpeechHttpClient(base_url="http://127.0.0.1:9880/", service_name="GPT-SoVITS")
    c3 = LocalSpeechHttpClient(base_url="http://127.0.0.1:19880", service_name="Qwen3-TTS")

    async with c1.open_client() as raw1, c2.open_client() as raw2, c3.open_client() as raw3:
        assert raw1 is raw2
        assert raw1 is not raw3
        assert not raw1.is_closed

    await close_shared_speech_http_clients()
    assert raw1.is_closed
    assert raw3.is_closed

    async with c1.open_client() as raw4:
        assert raw4 is not raw1
        assert not raw4.is_closed

    await close_shared_speech_http_clients()


def test_gptsovits_asset_and_merged_env_mtime_caches(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Item 7: GPT-SoVITS 资产探测与 load_merged_env 命中 mtime_ns 缓存并在变更后自动失效。"""
    clear_gptsovits_asset_cache()
    voice_dir = tmp_path / "voice"
    voice_dir.mkdir()
    assert not is_gptsovits_dir_ready(voice_dir)

    (voice_dir / "a.ckpt").write_bytes(b"ckpt")
    (voice_dir / "a.pth").write_bytes(b"pth")
    (voice_dir / "ref.wav").write_bytes(b"wav")
    ref_txt = voice_dir / "ref.txt"
    ref_txt.write_text("初始参考文本", encoding="utf-8")

    assert is_gptsovits_dir_ready(voice_dir)
    assets_1 = find_gptsovits_voice_assets(voice_dir)
    assets_2 = find_gptsovits_voice_assets(voice_dir)
    assert assets_1 is assets_2
    assert assets_1.ref_text == "初始参考文本"

    ref_txt.write_text("更新后的参考文本，长度变化", encoding="utf-8")
    assets_3 = find_gptsovits_voice_assets(voice_dir)
    assert assets_3 is not assets_1
    assert assets_3.ref_text == "更新后的参考文本，长度变化"
    clear_gptsovits_asset_cache(voice_dir)

    clear_merged_env_cache()
    env_file = tmp_path / ".env"
    env_file.write_text("FOO_TEST_KEY=alpha\n", encoding="utf-8")
    monkeypatch.setattr(config_mod, "ENV_FILE_PATH", env_file)
    monkeypatch.delenv("FOO_TEST_KEY", raising=False)

    first = load_merged_env()
    assert first["FOO_TEST_KEY"] == "alpha"
    second = load_merged_env()
    assert second["FOO_TEST_KEY"] == "alpha"
    assert second is not first

    env_file.write_text("FOO_TEST_KEY=beta_changed\n", encoding="utf-8")
    future_ns = time.time_ns() + 10_000_000_000
    os.utime(env_file, ns=(future_ns, future_ns))
    third = load_merged_env()
    assert third["FOO_TEST_KEY"] == "beta_changed"
    clear_merged_env_cache()


def test_unified_clause_splitter_and_webrtc_pipeline_inheritance() -> None:
    """Item 8: 三个切句器统一继承 ClauseSplitter；WebRtcStreamingPipeline 共享 VoiceTurnPipeline。"""
    assert issubclass(StandardSentenceSplitter, ClauseSplitter)
    assert issubclass(FastSentenceSplitter, ClauseSplitter)
    assert issubclass(WebRtcClauseSplitter, ClauseSplitter)
    assert issubclass(WebRtcStreamingPipeline, VoiceTurnPipeline)
    assert CompatWebRtcClauseSplitter is WebRtcClauseSplitter
    assert CompatWebRtcStreamingPipeline is WebRtcStreamingPipeline

    webrtc_splitter = WebRtcClauseSplitter()
    emitted = webrtc_splitter.feed("你好世界，今天天气真不错！继续说下去。")
    emitted.extend(webrtc_splitter.flush())
    assert len(emitted) >= 2
    assert emitted[0].startswith("你好世界")


@pytest.mark.asyncio
async def test_webrtc_session_vad_off_event_loop_and_prewarm_cleanup() -> None:
    """Item 3 & 4: Silero VAD 在独立工作线程执行且 _cleanup 取消孤儿预热任务。"""
    vad_thread_ids: list[int] = []

    class FakeVad:
        def feed(self, pcm: bytes) -> list[bytes]:
            vad_thread_ids.append(threading.get_ident())
            return [b"utterance"]

        def reset(self) -> None:
            vad_thread_ids.append(threading.get_ident())

        def force_flush(self) -> bytes | None:
            return None

    session = LiveKitRoomSession(
        room_name="room-test",
        agent_token="tok",
        user_id=1,
        user_identity="user-1",
        initial_cfg={"thread_id": str(uuid4())},
        chat_service=MagicMock(),
        voice_service=MagicMock(),
        ready_event=asyncio.Event(),
        startup_error=[],
    )
    session._server_vad = FakeVad()  # type: ignore[assignment]

    loop_thread_id = threading.get_ident()
    result = await session._run_vad(session._server_vad.feed, b"\x00\x00" * 160)
    assert result == [b"utterance"]
    assert vad_thread_ids and vad_thread_ids[0] != loop_thread_id

    cancelled = asyncio.Event()

    async def hanging_prewarm() -> None:
        try:
            await asyncio.sleep(60)
        except asyncio.CancelledError:
            cancelled.set()
            raise

    session._prewarm_task = asyncio.create_task(hanging_prewarm())
    await asyncio.sleep(0)
    await session._cleanup()
    assert cancelled.is_set()
    assert session._prewarm_task is None


def test_sherpa_onnx_decode_wav_returns_contiguous_float32_ndarray() -> None:
    """Item 9: 音频热路径零装箱，直接返回一维连续 np.float32 数组而非 Python list。"""
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(16000)
        samples = (np.sin(np.linspace(0, 2 * np.pi, 320)) * 16000).astype(np.int16)
        wf.writeframes(samples.tobytes())

    arr, sample_rate = _decode_wav_mono_float32(buf.getvalue())
    assert sample_rate == 16000
    assert isinstance(arr, np.ndarray)
    assert arr.dtype == np.float32
    assert arr.ndim == 1
    assert arr.flags["C_CONTIGUOUS"]
    assert arr.shape == (320,)


@pytest.mark.asyncio
async def test_compliance_coordinator_skips_write_lock_on_pass_and_short_circuits(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    """Item 11: 审核通过不抢 RunGate 写锁；语音默认短路、空规则短路；review_node 已清理。"""
    assert "review_node" not in _INTERNAL_MODEL_NODES

    monkeypatch.setattr(settings.review, "voice_enabled", False)
    monkeypatch.setattr(settings.review, "skip_when_no_rules", True)
    fake_strategy = AsyncMock(return_value=ReviewDecision(passed=True, comment="合规"))
    assert should_skip_post_reply_review(fake_strategy, None, voice_mode=True) is True
    assert should_skip_post_reply_review(fake_strategy, None, voice_mode=False) is False

    monkeypatch.setattr(compliance_mod, "DEFAULT_REVIEWER_INLINE_RULES", "")
    empty_policy_dir = tmp_path / "empty_policies"
    empty_policy_dir.mkdir()
    model_strategy = ModelReviewStrategy(
        resolve_model=MagicMock(),
        policy_dir=empty_policy_dir,
    )
    assert should_skip_post_reply_review(model_strategy, None, voice_mode=False) is True

    monkeypatch.setattr(settings.rabbitmq, "enabled", False)
    lock_acquired = 0

    @asynccontextmanager
    async def counting_lock(_thread_id):
        nonlocal lock_acquired
        lock_acquired += 1
        yield

    coordinator = PostReplyComplianceCoordinator()
    summary = RunExecutionSummary(
        run_id="run-1",
        thread_id=uuid4(),
        status="completed",
        reply_text="这是一条合规的回复。",
        final_message_id="msg-1",
    )
    snapshot = SimpleNamespace(values={"messages": []})
    task = coordinator.schedule(
        graph=MagicMock(),
        config={},
        summary=summary,
        snapshot=snapshot,
        review_strategy=fake_strategy,
        checkpoint_write_lock=counting_lock,
    )
    assert task is not None
    await coordinator.wait_all(timeout=5.0)
    assert lock_acquired == 0
