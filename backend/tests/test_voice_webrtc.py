"""LiveKit WebRTC 令牌签发、音频帧切分适配器、管道构建与状态检查单元测试。"""

from __future__ import annotations

from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from types import SimpleNamespace
from typing import Any
from uuid import uuid4

import jwt
import pytest

import numpy as np

from app.modules.voice.webrtc_session import (
    _LIVEKIT_FRAME_BYTES,
    LiveKitVoiceSessionManager,
    _build_webrtc_pipeline,
    _build_webrtc_turn_input,
    _LiveKitVoiceTransportAdapter,
    _ServerVadSegmenter,
    _SessionTelemetry,
    _record_session_turn_outcome,
    _TurnTelemetry,
    build_livekit_token,
)


def test_build_livekit_token_claims() -> None:
    secret = "test-livekit-secret-key-at-least-32-chars"
    token = build_livekit_token(
        api_key="agent_livekit_test",
        api_secret=secret,
        identity="user-42",
        room_name="voice-42-abc123",
        name="Alice",
        ttl_seconds=600,
    )
    decoded = jwt.decode(token, secret, algorithms=["HS256"])
    assert decoded["iss"] == "agent_livekit_test"
    assert decoded["sub"] == "user-42"
    assert decoded["name"] == "Alice"
    assert decoded["video"]["roomJoin"] is True
    assert decoded["video"]["room"] == "voice-42-abc123"
    assert decoded["video"]["canPublish"] is True
    assert decoded["video"]["canSubscribe"] is True
    assert decoded["video"]["canPublishData"] is True


@pytest.mark.asyncio
async def test_livekit_adapter_frames_20ms_pcm_and_events() -> None:
    events: list[dict[str, object]] = []
    frames: list[bytes] = []
    cleared = [0]

    async def send_json(payload: dict[str, object]) -> None:
        events.append(payload)

    async def capture_pcm(chunk: bytes) -> None:
        frames.append(chunk)

    adapter = _LiveKitVoiceTransportAdapter(
        turn_id=3,
        send_json=send_json,
        capture_pcm24k=capture_pcm,
        clear_audio=lambda: cleared.__setitem__(0, cleared[0] + 1),
    )

    await adapter.on_transcript("你好")
    await adapter.on_chat_event("token", {"content": "世界"})
    # 写入 2.5 帧 PCM，验证按 20ms（960B）对齐切分并在 on_done 补零刷新尾帧
    raw_pcm = b"\x01\x02" * (_LIVEKIT_FRAME_BYTES // 2 * 2 + 100)
    await adapter.on_audio_frame(0, "audio/pcm;rate=24000;channels=1;bits=16", raw_pcm)
    assert len(frames) == 2
    assert all(len(f) == _LIVEKIT_FRAME_BYTES for f in frames)

    await adapter.on_done("completed")
    assert len(frames) == 3
    assert len(frames[2]) == _LIVEKIT_FRAME_BYTES

    await adapter.on_audio_abort()
    assert cleared[0] == 1
    assert [e["type"] for e in events] == ["transcript", "token", "done", "audio_abort"]


def test_build_webrtc_turn_input_validation_and_types() -> None:
    tid = uuid4()
    vid = uuid4()
    kbid = uuid4()

    turn_input, err = _build_webrtc_turn_input(
        user_id=7,
        session_cfg={
            "thread_id": str(tid),
            "asr_model_id": "local:sensevoice-small",
            "voice_id": str(vid),
            "system_model_id": None,
            "speed": 1.8,
            "kb_ids": [str(kbid)],
            "models": {"chat": "deepseek"},
            "client_tts": False,
        },
        wav_bytes=b"RIFF....",
        text_override=None,
    )
    assert err is None
    assert turn_input is not None
    assert turn_input.user_id == 7
    assert turn_input.thread_id == tid
    assert turn_input.voice_id == vid
    assert turn_input.kb_ids == [kbid]
    assert turn_input.speed == 1.4
    assert turn_input.audio_bytes == b"RIFF...."
    assert turn_input.text is None
    assert turn_input.stream_pcm is True
    assert turn_input.skip_tts is False

    # 缺失或非法 UUID 应返回结构化错误而非抛出未捕获异常
    bad_input, bad_err = _build_webrtc_turn_input(
        user_id=7,
        session_cfg={"thread_id": "not-a-uuid"},
        wav_bytes=None,
        text_override="hi",
    )
    assert bad_input is None
    assert bad_err is not None and bad_err[0] == "INVALID_THREAD"


@pytest.mark.asyncio
async def test_webrtc_pipeline_execute_end_to_end() -> None:
    """回归测试：验证 WebRTC 路径正确以关键字参数构造 VoiceTurnPipeline 并调用 execute()。"""

    class _FakeVoiceService:
        async def transcribe(self, user_id: int, asr_model_id: str, wav_bytes: bytes) -> Any:
            del user_id, asr_model_id, wav_bytes
            return SimpleNamespace(text="测试一下语音通话")

        async def preview(self, user_id: int, payload: Any) -> tuple[AsyncIterator[bytes], str]:
            del user_id, payload

            async def _gen() -> AsyncIterator[bytes]:
                yield b"\x01\x00" * (_LIVEKIT_FRAME_BYTES // 2)

            return _gen(), "audio/pcm;rate=24000;channels=1;bits=16"

    class _FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, user_id: int, req: Any):
            del user_id
            yield "exec", "thread", req

        async def stream_run(self, execution: Any, thread: Any, prepared: Any):
            del execution, thread, prepared
            yield SimpleNamespace(event="token", data={"content": "收到，WebRTC 通话已恢复正常。"})
            yield SimpleNamespace(event="done", data={"status": "completed"})

    events: list[dict[str, object]] = []
    frames: list[bytes] = []

    async def send_json(payload: dict[str, object]) -> None:
        events.append(payload)

    async def capture_pcm(chunk: bytes) -> None:
        frames.append(chunk)

    pipeline = _build_webrtc_pipeline(
        voice_service=_FakeVoiceService(),  # type: ignore[arg-type]
        chat_service=_FakeChatService(),  # type: ignore[arg-type]
    )
    turn_input, err = _build_webrtc_turn_input(
        user_id=1,
        session_cfg={
            "thread_id": str(uuid4()),
            "system_model_id": "local:edge-tts:zh-CN-XiaoxiaoNeural",
            "speed": 1.0,
            "client_tts": False,
        },
        wav_bytes=b"RIFFfakewav",
        text_override=None,
    )
    assert err is None and turn_input is not None

    adapter = _LiveKitVoiceTransportAdapter(
        turn_id=1,
        send_json=send_json,
        capture_pcm24k=capture_pcm,
        clear_audio=lambda: None,
    )
    await pipeline.execute(turn_input, adapter)

    event_types = [e["type"] for e in events]
    assert "transcript" in event_types
    assert "token" in event_types
    assert event_types[-1] == "done"
    assert len(frames) >= 1
    assert all(len(f) == _LIVEKIT_FRAME_BYTES for f in frames)


def test_livekit_status_disabled_by_default() -> None:
    manager = LiveKitVoiceSessionManager()
    status = manager.get_status()
    assert status["enabled"] is False
    assert status["reason"] == "LIVEKIT_DISABLED"


def _make_pcm_frame(amplitude: float, ms: int = 20, sample_rate: int = 16_000) -> bytes:
    samples = int(sample_rate * ms / 1000)
    t = np.arange(samples, dtype=np.float32) / sample_rate
    wave = (np.sin(2.0 * np.pi * 440.0 * t) * amplitude * 32767.0).astype("<i2")
    return wave.tobytes()


def test_server_vad_cuts_at_420ms_silence_and_avoids_duplicate_flush() -> None:
    vad = _ServerVadSegmenter()
    silence = _make_pcm_frame(0.0, ms=20)
    speech = _make_pcm_frame(0.15, ms=20)

    # 先喂 100ms 静音作为预滚缓冲
    for _ in range(5):
        res = vad.feed(silence, ai_active=False)
        assert not res.speech_started
        assert res.utterance_wav is None

    # 喂入 360ms 语音（18 x 20ms）
    started = False
    for _ in range(18):
        res = vad.feed(speech, ai_active=False)
        if res.speech_started:
            started = True
        assert res.utterance_wav is None
    assert started is True
    assert vad.in_speech is True

    # 喂入 400ms 尾静音（20 帧）尚未切分，第 21 帧（420ms）应立刻切分输出 WAV
    for _ in range(20):
        res = vad.feed(silence, ai_active=False)
        assert res.utterance_wav is None
    cut = vad.feed(silence, ai_active=False)
    assert cut.speech_ended is True
    assert cut.utterance_wav is not None
    assert cut.utterance_wav[:4] == b"RIFF"
    assert vad.in_speech is False

    # 客户端滞后补发的 speech_end（force_flush）应幂等返回 None，避免重复触发轮次
    assert vad.force_flush() is None


def test_server_vad_barge_in_requires_higher_energy_when_ai_active() -> None:
    vad = _ServerVadSegmenter()
    soft = _make_pcm_frame(0.04, ms=20)  # RMS ~0.028，高于静默阈值但低于打断阈值 0.045
    loud = _make_pcm_frame(0.12, ms=20)  # RMS ~0.085，高于打断阈值

    for _ in range(15):
        res = vad.feed(soft, ai_active=True)
        assert not res.speech_started
        assert not res.barge_in

    triggered = False
    for _ in range(13):
        res = vad.feed(loud, ai_active=True)
        if res.speech_started and res.barge_in:
            triggered = True
            break
    assert triggered is True
def _make_tone_frame(freq_hz: float, amplitude: float, ms: int = 20, sample_rate: int = 16_000) -> bytes:
    samples = int(sample_rate * ms / 1000)
    t = np.arange(samples, dtype=np.float32) / sample_rate
    wave = (np.sin(2.0 * np.pi * freq_hz * t) * amplitude * 32767.0).astype("<i2")
    return wave.tobytes()


def _make_dc_frame(level: float, ms: int = 20, sample_rate: int = 16_000) -> bytes:
    samples = int(sample_rate * ms / 1000)
    val = int(max(-32768, min(32767, round(level * 32767.0))))
    return np.full(samples, val, dtype="<i2").tobytes()


def test_server_vad_adaptive_noise_floor_rejects_steady_noise_and_triggers_above_snr() -> None:
    vad = _ServerVadSegmenter()
    # 稳态高频背景噪声（如风扇/白噪嘶声，RMS ~0.042，ZCR 远高于人声范围）
    hiss_noise = _make_tone_frame(6500.0, 0.06, ms=20)
    # 适配底噪期间：稳态背景噪声不应误触发语音或打断，同时拉高自适应底噪与动态门限
    for _ in range(60):
        res = vad.feed(hiss_noise, ai_active=False)
        assert not res.speech_started
        assert not res.barge_in

    assert 0.03 <= vad.noise_floor_rms <= 0.08
    assert vad.effective_speech_rms > 0.07
    assert vad.effective_barge_in_rms > 0.09

    # 适配完成后，低于动态 SNR 门限的弱人声/环境串音（RMS ~0.042）不应误触发语音或打断
    weak_voice = _make_tone_frame(440.0, 0.06, ms=20)
    for _ in range(15):
        res = vad.feed(weak_voice, ai_active=False)
        assert not res.speech_started
        assert not res.barge_in
    for _ in range(15):
        res = vad.feed(weak_voice, ai_active=True)
        assert not res.speech_started
        assert not res.barge_in

    # 高于动态 SNR 门限的清晰人声（RMS ~0.212）应正常触发语音开始与打断
    strong_voice = _make_tone_frame(440.0, 0.30, ms=20)
    barge_in_triggered = False
    for _ in range(13):
        res = vad.feed(strong_voice, ai_active=True)
        if res.speech_started and res.barge_in:
            barge_in_triggered = True
            break
    assert barge_in_triggered is True

    # 重置后在非 ai_active 状态下同样可正常触发语音
    vad.reset()
    onset = vad.feed(strong_voice, ai_active=False)
    assert onset.speech_started is True
    assert onset.barge_in is False

    # 环境恢复安静后，底噪应快速向下收敛并保持在安全下限 0.003 以上
    vad.reset()
    high_floor = vad.noise_floor_rms
    silence = _make_pcm_frame(0.0, ms=20)
    for _ in range(30):
        vad.feed(silence, ai_active=False)
    assert vad.noise_floor_rms < high_floor * 0.35
    assert vad.noise_floor_rms >= 0.003


def test_server_vad_zcr_guard_rejects_hiss_and_dc_clicks() -> None:
    vad = _ServerVadSegmenter()
    dc_offset = _make_dc_frame(0.25, ms=20)
    high_hiss = _make_tone_frame(7000.0, 0.25, ms=20)

    for _ in range(12):
        res_dc = vad.feed(dc_offset, ai_active=False)
        assert not res_dc.speech_started
        res_hiss = vad.feed(high_hiss, ai_active=True)
        assert not res_hiss.speech_started
        assert not res_hiss.barge_in


def test_server_vad_result_amplitude_bounds() -> None:
    vad = _ServerVadSegmenter()
    empty_res = vad.feed(b"", ai_active=False)
    silence_res = vad.feed(_make_pcm_frame(0.0, ms=20), ai_active=False)
    speech_res = vad.feed(_make_pcm_frame(0.15, ms=20), ai_active=False)
    clipped_res = vad.feed(_make_dc_frame(-1.0, ms=20), ai_active=False)

    for res in (empty_res, silence_res, speech_res, clipped_res):
        assert 0.0 <= res.amplitude <= 1.0

    assert empty_res.amplitude == 0.0
    assert silence_res.amplitude == 0.0
    assert speech_res.amplitude > 0.0
    assert clipped_res.amplitude == 1.0


@pytest.mark.asyncio
async def test_webrtc_turn_and_session_telemetry_metrics() -> None:
    turn_tel = _TurnTelemetry(turn_id=1, trigger="vad_speech_end", started_at=100.0)
    turn_tel.mark_asr_done(now=100.22)
    turn_tel.mark_llm_first_token(now=100.57)
    turn_tel.mark_audio_published(now=100.82)
    turn_tel.mark_audio_published(now=100.84)
    turn_tel.mark_done("completed", now=101.50)

    assert turn_tel.asr_ms == 220.0
    assert turn_tel.llm_first_token_ms == 350.0
    assert turn_tel.ttfa_ms == 820.0
    assert turn_tel.total_ms == 1500.0
    assert turn_tel.audio_frames_published == 2
    fields = turn_tel.to_log_fields()
    assert fields["asr_ms"] == 220.0
    assert fields["llm_first_token_ms"] == 350.0
    assert fields["ttfa_ms"] == 820.0

    # text_turn 跳过 ASR，asr_ms 应为 None，llm_first_token_ms 从 started_at 起算
    text_tel = _TurnTelemetry(turn_id=2, trigger="text_turn", started_at=200.0)
    text_tel.mark_asr_done(now=200.05)
    text_tel.mark_llm_first_token(now=200.30)
    assert text_tel.asr_ms is None
    assert text_tel.llm_first_token_ms == 300.0

    # Adapter 集成验证：回调应自动填充遥测字段
    live_tel = _TurnTelemetry(turn_id=3, trigger="vad_speech_end", started_at=0.0)
    events: list[dict[str, object]] = []
    frames: list[bytes] = []

    async def send_json(payload: dict[str, object]) -> None:
        events.append(payload)

    async def capture_pcm(chunk: bytes) -> None:
        frames.append(chunk)

    adapter = _LiveKitVoiceTransportAdapter(
        turn_id=3,
        send_json=send_json,
        capture_pcm24k=capture_pcm,
        clear_audio=lambda: None,
        telemetry=live_tel,
    )
    await adapter.on_transcript("你好")
    await adapter.on_chat_event("token", {"content": "你好！"})
    await adapter.on_audio_frame(0, "audio/pcm;rate=24000;channels=1;bits=16", b"\x01\x00" * (_LIVEKIT_FRAME_BYTES // 2))
    await adapter.on_done("completed")
    assert live_tel.asr_ms is not None
    assert live_tel.llm_first_token_ms is not None
    assert live_tel.ttfa_ms is not None
    assert live_tel.audio_frames_published == 1
    assert live_tel.status == "completed"

    # 会话级统计验证
    sess_tel = _SessionTelemetry(room_name="voice-1-test", user_id=1, started_at=10.0)
    sess_tel.record_turn_start()
    sess_tel.record_turn_completed()
    sess_tel.record_barge_in()
    sess_fields = sess_tel.to_log_fields(now=25.5)
    assert sess_fields["turns_started"] == 1
    assert sess_fields["turns_completed"] == 1
    assert sess_fields["barge_in_count"] == 1
    assert sess_fields["duration_s"] == 15.5


def test_server_vad_noise_floor_not_contaminated_by_ai_echo_or_intra_speech_pause() -> None:
    vad = _ServerVadSegmenter()
    initial_floor = vad.noise_floor_rms
    # AI 播报期间存在低于打断门限（0.045）但高于初始底噪的残余回声（RMS ~0.028）
    echo_frame = _make_tone_frame(440.0, 0.04, ms=20)
    for _ in range(40):
        res = vad.feed(echo_frame, ai_active=True)
        assert not res.speech_started
        assert not res.barge_in
    assert vad.noise_floor_rms <= initial_floor

    # 正常说话进入 in_speech 后，词间轻音/停顿（低于 speech_thr 但高于底噪）也不应抬高底噪
    speech_frame = _make_tone_frame(440.0, 0.18, ms=20)
    soft_pause_frame = _make_tone_frame(440.0, 0.018, ms=20)  # RMS ~0.0127 < 0.018, > 0.006
    onset = vad.feed(speech_frame, ai_active=False)
    assert onset.speech_started is True
    floor_before_pause = vad.noise_floor_rms
    for _ in range(10):
        vad.feed(soft_pause_frame, ai_active=False)
    assert vad.in_speech is True
    assert vad.noise_floor_rms <= floor_before_pause


def test_record_session_turn_outcome_respects_turn_status() -> None:
    sess = _SessionTelemetry(room_name="voice-1-outcome", user_id=1, started_at=0.0)

    t_ok = _TurnTelemetry(turn_id=1, trigger="vad_speech_end", started_at=1.0)
    t_ok.mark_done("completed", now=2.0)
    sess.record_turn_start()
    _record_session_turn_outcome(sess, t_ok)

    t_err = _TurnTelemetry(turn_id=2, trigger="vad_speech_end", started_at=3.0)
    t_err.mark_done("error", now=3.5)
    sess.record_turn_start()
    _record_session_turn_outcome(sess, t_err)

    t_cancel = _TurnTelemetry(turn_id=3, trigger="text_turn", started_at=4.0)
    t_cancel.mark_done("cancelled", now=4.2)
    sess.record_turn_start()
    _record_session_turn_outcome(sess, t_cancel)

    fields = sess.to_log_fields(now=5.0)
    assert fields["turns_started"] == 3
    assert fields["turns_completed"] == 1
    assert fields["turns_failed"] == 1
    assert fields["turns_cancelled"] == 1


def test_voice_speed_bounds_are_unified_across_schemas() -> None:
    from pydantic import ValidationError
    from app.modules.voice.schemas import (
        VOICE_SPEED_MAX,
        VOICE_SPEED_MIN,
        PlaybackRequest,
        WebRtcSessionRequest,
    )

    assert VOICE_SPEED_MIN == 0.8
    assert VOICE_SPEED_MAX == 1.4

    assert PlaybackRequest(system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural", speed=0.8).speed == 0.8
    assert PlaybackRequest(system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural", speed=1.4).speed == 1.4
    assert WebRtcSessionRequest(speed=0.8).speed == 0.8
    assert WebRtcSessionRequest(speed=1.4).speed == 1.4

    for bad in (0.5, 0.79, 1.41, 2.0):
        with pytest.raises(ValidationError):
            PlaybackRequest(system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural", speed=bad)
        with pytest.raises(ValidationError):
            WebRtcSessionRequest(speed=bad)


def test_streaming_zipformer_session_incremental_feed_and_finish() -> None:
    from app.infra.speech.providers.sherpa_streaming_asr import StreamingZipformerSession

    class _FakeStream:
        def __init__(self) -> None:
            self.chunks: list[tuple[int, int]] = []
            self.finished = False

        def accept_waveform(self, sr: int, samples: list[float]) -> None:
            self.chunks.append((sr, len(samples)))

        def input_finished(self) -> None:
            self.finished = True

    class _FakeRecognizer:
        def __init__(self) -> None:
            self.decode_calls = 0
            self.ready_budget = 0

        def create_stream(self) -> _FakeStream:
            return _FakeStream()

        def is_ready(self, stream: _FakeStream) -> bool:
            del stream
            if self.ready_budget > 0:
                self.ready_budget -= 1
                return True
            return False

        def decode_stream(self, stream: _FakeStream) -> None:
            del stream
            self.decode_calls += 1

        def get_result(self, stream: _FakeStream) -> str:
            return "你好世界" if stream.finished else "你好"

    rec = _FakeRecognizer()
    sess = StreamingZipformerSession(rec)
    pcm = _make_pcm_frame(0.1, ms=60)
    rec.ready_budget = 1
    assert sess.feed_pcm16(pcm) == "你好"
    rec.ready_budget = 1
    assert sess.finish() == "你好世界"
    assert rec.decode_calls == 2
    assert sess.finish() == ""


@pytest.mark.asyncio
async def test_gptsovits_adapter_uses_streaming_mode_2_and_4kb_chunks(tmp_path: Any) -> None:
    import httpx
    from app.infra.speech.providers.base import TtsRequest
    from app.infra.speech.providers.gptsovits import (
        GptSovitsTtsAdapter,
        reset_gptsovits_endpoint_state,
    )

    reset_gptsovits_endpoint_state()
    (tmp_path / "demo.ckpt").write_bytes(b"ckpt")
    (tmp_path / "demo.pth").write_bytes(b"pth")
    (tmp_path / "ref.wav").write_bytes(b"RIFFref")
    (tmp_path / "ref.txt").write_text("参考文本", encoding="utf-8")

    captured_payload: dict[str, Any] = {}

    def _handler(request: httpx.Request) -> httpx.Response:
        if request.url.path in ("/set_gpt_weights", "/set_sovits_weights"):
            return httpx.Response(200, text="success")
        assert request.url.path == "/tts"
        import json
        captured_payload.update(json.loads(request.content.decode("utf-8")))
        return httpx.Response(200, content=b"RIFF" + b"\x00" * 12000, headers={"content-type": "audio/wav"})

    adapter = GptSovitsTtsAdapter(
        base_url="http://127.0.0.1:9880",
        voice_dir=tmp_path,
        streaming_mode=2,
        transport=httpx.MockTransport(_handler),
    )
    chunks = [c async for c in adapter.synthesize(TtsRequest(text="测试流式合成", speed=1.0))]
    assert captured_payload["streaming_mode"] == 2
    assert captured_payload["media_type"] == "wav"
    assert captured_payload["batch_size"] == 1
    assert captured_payload["parallel_infer"] is True
    assert len(chunks) >= 3
    assert len(chunks[0]) == 4096


@pytest.mark.asyncio
async def test_webrtc_streaming_pipeline_skips_offline_asr_when_text_predecoded() -> None:
    from app.modules.voice.webrtc_pipeline import WebRtcStreamingPipeline

    transcribe_called = False

    class _FakeVoiceService:
        async def transcribe(self, user_id: int, asr_model_id: str, wav_bytes: bytes) -> Any:
            nonlocal transcribe_called
            transcribe_called = True
            return SimpleNamespace(text="should-not-run")

        async def preview(self, user_id: int, payload: Any) -> tuple[AsyncIterator[bytes], str]:
            del user_id, payload

            async def _gen() -> AsyncIterator[bytes]:
                yield b"\x01\x00" * (_LIVEKIT_FRAME_BYTES // 2)

            return _gen(), "audio/pcm;rate=24000;channels=1;bits=16"

    class _FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, user_id: int, req: Any):
            del user_id
            yield "exec", "thread", req

        async def stream_run(self, execution: Any, thread: Any, prepared: Any):
            del execution, thread, prepared
            yield SimpleNamespace(event="token", data={"content": "好的，马上开始。"})
            yield SimpleNamespace(event="done", data={"status": "completed"})

    events: list[dict[str, object]] = []
    frames: list[bytes] = []

    async def send_json(payload: dict[str, object]) -> None:
        events.append(payload)

    async def capture_pcm(chunk: bytes) -> None:
        frames.append(chunk)

    pipeline = WebRtcStreamingPipeline(
        voice_service=_FakeVoiceService(),  # type: ignore[arg-type]
        chat_service=_FakeChatService(),  # type: ignore[arg-type]
    )
    turn_input, err = _build_webrtc_turn_input(
        user_id=1,
        session_cfg={"thread_id": str(uuid4()), "system_model_id": "local:edge-tts:zh-CN-XiaoxiaoNeural"},
        wav_bytes=None,
        text_override="流式实时转写文本",
    )
    assert err is None and turn_input is not None
    adapter = _LiveKitVoiceTransportAdapter(
        turn_id=9,
        send_json=send_json,
        capture_pcm24k=capture_pcm,
        clear_audio=lambda: None,
    )
    await pipeline.execute(turn_input, adapter)
    assert transcribe_called is False
    assert any(e.get("type") == "transcript" and e.get("text") == "流式实时转写文本" for e in events)
    assert len(frames) >= 1


@pytest.mark.asyncio
async def test_webrtc_client_asr_skips_server_vad_and_handles_text_turn() -> None:
    import asyncio
    from unittest.mock import AsyncMock, MagicMock
    from app.modules.voice.webrtc_session import LiveKitRoomSession

    session = LiveKitRoomSession(
        room_name="voice-client-asr",
        agent_token="tok",
        user_id=1,
        user_identity="user-1",
        initial_cfg={"thread_id": "00000000-0000-0000-0000-000000000001", "client_asr": True},
        voice_service=MagicMock(),
        chat_service=MagicMock(),
        ready_event=asyncio.Event(),
        startup_error=[],
    )
    assert session._is_client_asr() is True
    assert session._should_use_two_pass_preview() is False

    start_mock = AsyncMock()
    session._start_new_turn = start_mock  # type: ignore[method-assign]
    session._send_json = AsyncMock()  # type: ignore[method-assign]

    # client_asr=True 时 speech_end 应直接忽略
    await session._dispatch_cmd({"type": "speech_end"})
    start_mock.assert_not_awaited()

    # text_turn 正常触发
    await session._dispatch_cmd({"type": "text_turn", "text": "端侧识别结果"})
    start_mock.assert_awaited_once()
    args, kwargs = start_mock.await_args
    assert args == (None, "端侧识别结果")
    assert kwargs["trigger"] == "text_turn"


def test_streaming_zipformer_zip_builder(tmp_path: Path) -> None:
    import zipfile
    from app.infra.speech import collect_streaming_zipformer_assets, get_or_build_streaming_zipformer_zip

    model_dir = tmp_path / "zipformer"
    model_dir.mkdir()
    for name in ("encoder-epoch-99.int8.onnx", "decoder-epoch-99.int8.onnx", "joiner-epoch-99.int8.onnx", "tokens.txt"):
        (model_dir / name).write_bytes(b"mock-" + name.encode("utf-8"))

    assets = collect_streaming_zipformer_assets(model_dir)
    assert len(assets) == 4
    archive = get_or_build_streaming_zipformer_zip(assets, cache_dir=tmp_path / "cache")
    assert archive.is_file()
    with zipfile.ZipFile(archive, "r") as zf:
        assert sorted(zf.namelist()) == [
            "decoder-epoch-99.int8.onnx",
            "encoder-epoch-99.int8.onnx",
            "joiner-epoch-99.int8.onnx",
            "tokens.txt",
        ]


@pytest.mark.asyncio
async def test_webrtc_two_pass_preview_never_feeds_zipformer_to_llm() -> None:
    import asyncio
    from types import SimpleNamespace
    from unittest.mock import AsyncMock, MagicMock
    from app.infra.speech import LOCAL_ASR_SENSEVOICE_ID, LOCAL_ASR_STREAMING_ZIPFORMER_ID
    from app.modules.voice.webrtc_session import LiveKitRoomSession

    # 即使旧客户端传入 local:sherpa-streaming-zipformer，Two-Pass 也必须将 Pass-2 归一化为 SenseVoiceSmall
    session = LiveKitRoomSession(
        room_name="voice-two-pass",
        agent_token="tok",
        user_id=1,
        user_identity="user-1",
        initial_cfg={
            "thread_id": "00000000-0000-0000-0000-000000000001",
            "asr_model_id": LOCAL_ASR_STREAMING_ZIPFORMER_ID,
        },
        voice_service=MagicMock(),
        chat_service=MagicMock(),
        ready_event=asyncio.Event(),
        startup_error=[],
    )
    assert session._session_cfg["asr_model_id"] == LOCAL_ASR_SENSEVOICE_ID

    fake_zipformer = MagicMock()
    partial_iter = iter(["你好", "你好世界"])
    fake_zipformer.feed_pcm16.side_effect = lambda _chunk: next(partial_iter, "你好世界")
    session._streaming_asr = fake_zipformer
    assert session._should_use_two_pass_preview() is True

    sent_events: list[dict[str, object]] = []

    async def capture_send(payload: dict[str, object]) -> None:
        sent_events.append(payload)

    start_mock = AsyncMock()
    session._send_json = capture_send  # type: ignore[method-assign]
    session._start_new_turn = start_mock  # type: ignore[method-assign]

    speech_frame = _make_tone_frame(440.0, 0.25, ms=40)
    silence_frame = _make_pcm_frame(0.0, ms=40)

    # 构造假 AudioStream：10 帧人声 (400ms) + 12 帧静音 (480ms > 420ms)
    class _FakeAudioStream:
        def __init__(self, track: object, sample_rate: int, num_channels: int) -> None:
            del track, sample_rate, num_channels
            self._frames = [speech_frame] * 10 + [silence_frame] * 12

        def __aiter__(self):
            return self

        async def __anext__(self):
            if not self._frames:
                raise StopAsyncIteration
            return SimpleNamespace(frame=SimpleNamespace(data=self._frames.pop(0)))

        async def aclose(self) -> None:
            return None

    session._rtc = SimpleNamespace(AudioStream=_FakeAudioStream)
    await session._consume_remote_audio(object())

    # Pass-1 必须实时推送 transcript_partial 给前端预览
    partials = [e["text"] for e in sent_events if e.get("type") == "transcript_partial"]
    assert partials == ["你好", "你好世界"]

    # Pass-2 必须把完整 utterance_wav 交给 SenseVoiceSmall，严禁调用 Zipformer.finish() 或把残缺文本喂给 LLM
    fake_zipformer.finish.assert_not_called()
    assert fake_zipformer.reset.call_count >= 2
    start_mock.assert_awaited_once()
    args, kwargs = start_mock.await_args
    assert isinstance(args[0], bytes) and len(args[0]) > 44
    assert args[1] is None
    assert kwargs["trigger"] == "vad_speech_end"


def test_server_vad_silero_engine_barge_in_and_segment_end() -> None:
    class _FakeSileroVad:
        def __init__(self) -> None:
            self.detected = False
            self.segments: list[object] = []
            self.windows_fed = 0
            self.reset_calls = 0

        def accept_waveform(self, samples: np.ndarray) -> None:
            assert len(samples) == 512
            self.windows_fed += 1

        def is_speech_detected(self) -> bool:
            return self.detected

        def empty(self) -> bool:
            return len(self.segments) == 0

        def pop(self) -> None:
            self.segments.pop(0)

        def reset(self) -> None:
            self.detected = False
            self.segments.clear()
            self.reset_calls += 1

    fake_silero = _FakeSileroVad()
    vad = _ServerVadSegmenter(silero_vad=fake_silero)
    assert vad.engine == "silero"

    # 32ms @ 16kHz = 512 samples
    voice_32ms = _make_tone_frame(440.0, 0.15, ms=32)

    # AI 播报期间：需连续 >= 120ms (4 帧 * 32ms = 128ms) 才触发打断
    fake_silero.detected = True
    for i in range(3):
        res = vad.feed(voice_32ms, ai_active=True)
        assert not res.speech_started
        assert not res.barge_in
    barge_res = vad.feed(voice_32ms, ai_active=True)
    assert barge_res.speech_started is True
    assert barge_res.barge_in is True
    assert barge_res.pre_roll_pcm is not None
    assert vad.in_speech is True

    # 句尾 Silero 输出已完成片段 -> 返回 utterance_wav
    fake_silero.detected = False
    fake_silero.segments.append(object())
    end_res = vad.feed(voice_32ms, ai_active=False)
    assert end_res.speech_ended is True
    assert isinstance(end_res.utterance_wav, bytes) and len(end_res.utterance_wav) > 44
    assert vad.in_speech is False

    # 短暂杂音（未产出完整片段即掉回 False）-> 静默丢弃不提交 WAV
    fake_silero.detected = True
    start2 = vad.feed(voice_32ms, ai_active=False)
    assert start2.speech_started is True
    fake_silero.detected = False
    drop_res = vad.feed(voice_32ms, ai_active=False)
    assert drop_res.speech_ended is True
    assert drop_res.utterance_wav is None


def test_server_vad_rejects_brief_echo_barge_in() -> None:
    vad = _ServerVadSegmenter()
    assert vad._silence_end_ms == 420.0
    # 180ms 突发回声（RMS ~0.06 < 0.075 且不足 260ms）不得触发误打断
    sample = int(0.06 * 32768)
    frame_20ms = (sample.to_bytes(2, "little", signed=True) * 320)
    for _ in range(9):
        res = vad.feed(frame_20ms, ai_active=True)
        assert res.barge_in is False
