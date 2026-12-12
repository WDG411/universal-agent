"""WS 与 WebRTC 共享语音会话配置解析与校验单元测试（session_config.py）。"""

from __future__ import annotations

from uuid import uuid4

from app.modules.voice.session_config import (
    DEFAULT_ASR_MODEL_ID,
    DEFAULT_SYSTEM_VOICE_ID,
    apply_session_start_payload,
    build_initial_session_config,
    build_voice_turn_input,
)


def test_build_initial_session_config_defaults_and_voice_exclusion() -> None:
    default_cfg = build_initial_session_config()
    assert default_cfg["asr_model_id"] == DEFAULT_ASR_MODEL_ID
    assert default_cfg["system_model_id"] == DEFAULT_SYSTEM_VOICE_ID
    assert default_cfg["voice_id"] is None
    assert default_cfg["speed"] == 1.0
    assert default_cfg["stream_pcm"] is False
    assert default_cfg["client_tts"] is False

    vid = str(uuid4())
    custom_cfg = build_initial_session_config({"voice_id": vid, "speed": 1.25}, stream_pcm=True)
    assert custom_cfg["voice_id"] == vid
    assert custom_cfg["system_model_id"] is None
    assert custom_cfg["speed"] == 1.25
    assert custom_cfg["stream_pcm"] is True


def test_apply_session_start_payload_handles_voice_switch_and_stream_pcm_flag() -> None:
    cfg = build_initial_session_config()
    vid = str(uuid4())

    apply_session_start_payload(
        cfg,
        {"voice_id": vid, "stream_pcm": True, "client_tts": True},
        allow_stream_pcm=True,
    )
    assert cfg["voice_id"] == vid
    assert cfg["system_model_id"] is None
    assert cfg["stream_pcm"] is True
    assert cfg["client_tts"] is True

    # 切回系统音色时自动清空 voice_id；WebRTC 路径不允许覆写 stream_pcm
    apply_session_start_payload(
        cfg,
        {"system_model_id": "local:qwen3-tts:serena", "stream_pcm": False},
        allow_stream_pcm=False,
    )
    assert cfg["system_model_id"] == "local:qwen3-tts:serena"
    assert cfg["voice_id"] is None
    assert cfg["stream_pcm"] is True


def test_build_voice_turn_input_validation_and_speed_clamping() -> None:
    tid = uuid4()
    vid = uuid4()
    kbid = uuid4()

    turn_input, err = build_voice_turn_input(
        user_id=42,
        session_cfg={
            "thread_id": str(tid),
            "asr_model_id": "local:qwen3-asr:0.6b",
            "voice_id": str(vid),
            "system_model_id": None,
            "speed": 2.5,
            "kb_ids": [str(kbid)],
            "models": {"chat": "deepseek-chat"},
            "stream_pcm": False,
            "client_tts": True,
        },
        wav_bytes=b"RIFF",
        text_override=None,
        force_stream_pcm=True,
    )
    assert err is None
    assert turn_input is not None
    assert turn_input.user_id == 42
    assert turn_input.thread_id == tid
    assert turn_input.asr_model_id == "local:qwen3-asr:0.6b"
    assert turn_input.voice_id == vid
    assert turn_input.kb_ids == [kbid]
    assert turn_input.speed == 1.4
    assert turn_input.stream_pcm is True
    assert turn_input.skip_tts is True

    # 缺失 thread_id
    missing, missing_err = build_voice_turn_input(
        user_id=1, session_cfg={}, wav_bytes=None, text_override="hi",
    )
    assert missing is None and missing_err is not None and missing_err[0] == "MISSING_THREAD"

    # 非法 thread_id
    bad_thread, bad_thread_err = build_voice_turn_input(
        user_id=1, session_cfg={"thread_id": "invalid"}, wav_bytes=None, text_override="hi",
    )
    assert bad_thread is None and bad_thread_err is not None and bad_thread_err[0] == "INVALID_THREAD"

    # 非法 speed (NaN) / kb_ids / models
    for bad_cfg in (
        {"thread_id": str(tid), "speed": float("nan")},
        {"thread_id": str(tid), "kb_ids": "not-a-list"},
        {"thread_id": str(tid), "models": {"chat": 123}},
    ):
        res, res_err = build_voice_turn_input(
            user_id=1, session_cfg=bad_cfg, wav_bytes=None, text_override="hi",
        )
        assert res is None and res_err is not None and res_err[0] == "INVALID_SESSION_CONFIG"
