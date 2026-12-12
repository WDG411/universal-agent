"""LiveKit WebRTC 语音交互轮次与会话级 QoS 延迟遥测。"""

from __future__ import annotations

from dataclasses import dataclass
import time
from typing import Any


@dataclass(slots=True)
class TurnTelemetry:
    """单轮 WebRTC 语音交互延迟与 QoS 遥测记录（基于单调时钟）。"""

    turn_id: int
    trigger: str
    started_at: float
    asr_done_at: float | None = None
    llm_first_token_at: float | None = None
    first_audio_at: float | None = None
    completed_at: float | None = None
    status: str = "running"
    audio_frames_published: int = 0

    def mark_asr_done(self, now: float | None = None) -> None:
        if self.trigger == "text_turn":
            return
        if self.asr_done_at is None:
            self.asr_done_at = time.monotonic() if now is None else now

    def mark_llm_first_token(self, now: float | None = None) -> None:
        if self.llm_first_token_at is None:
            self.llm_first_token_at = time.monotonic() if now is None else now

    def mark_audio_published(self, now: float | None = None) -> None:
        self.audio_frames_published += 1
        if self.first_audio_at is None:
            self.first_audio_at = time.monotonic() if now is None else now

    def mark_done(self, status: str, now: float | None = None) -> None:
        self.status = status
        if self.completed_at is None:
            self.completed_at = time.monotonic() if now is None else now

    @property
    def asr_ms(self) -> float | None:
        if self.asr_done_at is None:
            return None
        return round(max(0.0, (self.asr_done_at - self.started_at) * 1000.0), 1)

    @property
    def llm_first_token_ms(self) -> float | None:
        if self.llm_first_token_at is None:
            return None
        anchor = self.asr_done_at if self.asr_done_at is not None else self.started_at
        return round(max(0.0, (self.llm_first_token_at - anchor) * 1000.0), 1)

    @property
    def ttfa_ms(self) -> float | None:
        if self.first_audio_at is None:
            return None
        return round(max(0.0, (self.first_audio_at - self.started_at) * 1000.0), 1)

    @property
    def total_ms(self) -> float | None:
        if self.completed_at is None:
            return None
        return round(max(0.0, (self.completed_at - self.started_at) * 1000.0), 1)

    def to_log_fields(self) -> dict[str, Any]:
        return {
            "turn_id": self.turn_id,
            "trigger": self.trigger,
            "status": self.status,
            "asr_ms": self.asr_ms,
            "llm_first_token_ms": self.llm_first_token_ms,
            "ttfa_ms": self.ttfa_ms,
            "total_ms": self.total_ms,
            "audio_frames_published": self.audio_frames_published,
        }


@dataclass(slots=True)
class SessionTelemetry:
    """单房间 WebRTC 会话级 QoS 计数器与持续时长统计。"""

    room_name: str
    user_id: int
    started_at: float
    turns_started: int = 0
    turns_completed: int = 0
    turns_cancelled: int = 0
    turns_failed: int = 0
    barge_in_count: int = 0

    def record_turn_start(self) -> None:
        self.turns_started += 1

    def record_turn_completed(self) -> None:
        self.turns_completed += 1

    def record_turn_cancelled(self) -> None:
        self.turns_cancelled += 1

    def record_turn_failed(self) -> None:
        self.turns_failed += 1

    def record_barge_in(self) -> None:
        self.barge_in_count += 1

    def duration_s(self, now: float | None = None) -> float:
        end = time.monotonic() if now is None else now
        return round(max(0.0, end - self.started_at), 2)

    def to_log_fields(self, now: float | None = None) -> dict[str, Any]:
        return {
            "room": self.room_name,
            "user_id": self.user_id,
            "turns_started": self.turns_started,
            "turns_completed": self.turns_completed,
            "turns_cancelled": self.turns_cancelled,
            "turns_failed": self.turns_failed,
            "barge_in_count": self.barge_in_count,
            "duration_s": self.duration_s(now),
        }


def record_session_turn_outcome(
    session_telemetry: SessionTelemetry,
    turn_telemetry: TurnTelemetry,
) -> None:
    """根据轮次最终状态准确累加会话级成功/失败/取消计数。"""
    if turn_telemetry.status == "error":
        session_telemetry.record_turn_failed()
    elif turn_telemetry.status == "cancelled":
        session_telemetry.record_turn_cancelled()
    else:
        session_telemetry.record_turn_completed()


_TurnTelemetry = TurnTelemetry
_SessionTelemetry = SessionTelemetry
_record_session_turn_outcome = record_session_turn_outcome
