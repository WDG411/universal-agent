"""WebSocket 与 WebRTC 实时语音通道共享的会话配置解析、默认值归一与校验工具。"""

from __future__ import annotations

import math
from typing import Any
from uuid import UUID

from app.infra.speech import BUILTIN_EDGE_VOICES, LOCAL_ASR_SENSEVOICE_ID

from .pipeline import VoiceTurnInput
from .schemas import VOICE_SPEED_MAX, VOICE_SPEED_MIN

DEFAULT_ASR_MODEL_ID = LOCAL_ASR_SENSEVOICE_ID
DEFAULT_SYSTEM_VOICE_ID = BUILTIN_EDGE_VOICES[0].id
DEFAULT_TTS_CONCURRENCY = 4

_COMMON_SESSION_KEYS: tuple[str, ...] = (
    "thread_id",
    "asr_model_id",
    "voice_id",
    "system_model_id",
    "speed",
    "kb_ids",
    "models",
    "client_asr",
    "client_tts",
)


def default_system_voice_id(voice_id: Any = None) -> str | None:
    """未指定私有音色时返回默认系统音色 ID，否则返回 None。"""
    return None if voice_id else DEFAULT_SYSTEM_VOICE_ID


def build_initial_session_config(
    initial_cfg: dict[str, Any] | None = None,
    *,
    stream_pcm: bool = False,
) -> dict[str, Any]:
    """构建标准化的实时语音会话配置字典（供 WS 与 WebRTC 共用）。"""
    src = initial_cfg or {}
    voice_id = src.get("voice_id")
    raw_system = src.get("system_model_id")
    resolved_system = raw_system if raw_system else default_system_voice_id(voice_id)
    raw_speed = src.get("speed")
    return {
        "thread_id": src.get("thread_id"),
        "asr_model_id": src.get("asr_model_id") or DEFAULT_ASR_MODEL_ID,
        "voice_id": voice_id,
        "system_model_id": resolved_system,
        "speed": float(raw_speed) if raw_speed is not None else 1.0,
        "kb_ids": list(src.get("kb_ids") or []),
        "models": dict(src.get("models") or {}),
        "stream_pcm": stream_pcm or bool(src.get("stream_pcm")),
        "client_asr": bool(src.get("client_asr")),
        "client_tts": bool(src.get("client_tts")),
    }


def apply_session_start_payload(
    session_cfg: dict[str, Any],
    data: dict[str, Any],
    *,
    allow_stream_pcm: bool = True,
) -> dict[str, Any]:
    """将客户端发来的 session_start 载荷合入 session_cfg，并保持 voice_id 与 system_model_id 互斥。"""
    keys = (*_COMMON_SESSION_KEYS, "stream_pcm") if allow_stream_pcm else _COMMON_SESSION_KEYS
    for key in keys:
        if key in data:
            session_cfg[key] = data[key]

    if data.get("voice_id") and "system_model_id" not in data:
        session_cfg["system_model_id"] = None
    elif data.get("system_model_id") and "voice_id" not in data:
        session_cfg["voice_id"] = None
    return session_cfg


def build_voice_turn_input(
    *,
    user_id: int,
    session_cfg: dict[str, Any],
    wav_bytes: bytes | None,
    text_override: str | None,
    force_stream_pcm: bool | None = None,
    max_tts_concurrency: int = DEFAULT_TTS_CONCURRENCY,
) -> tuple[VoiceTurnInput | None, tuple[str, str] | None]:
    """校验会话配置并构造 VoiceTurnInput；非法字段返回结构化 (code, message) 错误。"""
    thread_raw = session_cfg.get("thread_id")
    if not thread_raw:
        return None, ("MISSING_THREAD", "缺少会话 ID")
    try:
        thread_uuid = UUID(str(thread_raw))
    except ValueError:
        return None, ("INVALID_THREAD", "会话 ID 格式无效")

    raw_voice_id = session_cfg.get("voice_id")
    raw_kb_ids = session_cfg.get("kb_ids")
    raw_speed = session_cfg.get("speed")
    raw_models = session_cfg.get("models")
    try:
        voice_uuid = UUID(str(raw_voice_id)) if raw_voice_id else None
        if raw_kb_ids is None:
            kb_ids: list[UUID] = []
        elif isinstance(raw_kb_ids, list):
            kb_ids = [UUID(str(x)) for x in raw_kb_ids]
        else:
            raise TypeError("kb_ids 必须为数组")

        speed_val = 1.0 if raw_speed is None else float(raw_speed)
        if not math.isfinite(speed_val):
            raise ValueError("speed 必须为有限数值")
        speed = max(VOICE_SPEED_MIN, min(VOICE_SPEED_MAX, speed_val))

        if raw_models is None:
            models_map: dict[str, str] = {}
        elif isinstance(raw_models, dict) and all(
            isinstance(k, str) and isinstance(v, str) for k, v in raw_models.items()
        ):
            models_map = dict(raw_models)
        else:
            raise TypeError("models 必须为字符串键值映射")
    except (ValueError, TypeError):
        return None, ("INVALID_SESSION_CONFIG", "会话参数格式无效")

    raw_system_model = session_cfg.get("system_model_id")
    stream_pcm = bool(session_cfg.get("stream_pcm")) if force_stream_pcm is None else force_stream_pcm
    turn_input = VoiceTurnInput(
        user_id=user_id,
        thread_id=thread_uuid,
        asr_model_id=str(session_cfg.get("asr_model_id") or DEFAULT_ASR_MODEL_ID),
        voice_id=voice_uuid,
        system_model_id=str(raw_system_model) if raw_system_model else None,
        speed=speed,
        kb_ids=kb_ids,
        models=models_map,
        audio_bytes=wav_bytes,
        text=text_override,
        stream_pcm=stream_pcm,
        skip_tts=bool(session_cfg.get("client_tts")),
        max_tts_concurrency=max_tts_concurrency,
    )
    return turn_input, None
