from datetime import datetime
from typing import Literal
from uuid import UUID

from pydantic import BaseModel, Field, StrictBool, model_validator

from app.common.schemas import OkResponse
from app.modules.models.schemas import ModelId

VoiceStatus = Literal["pending", "ready", "failed"]
BargeInAction = Literal["interrupt", "ignore"]

VOICE_SPEED_MIN = 0.8
VOICE_SPEED_MAX = 1.4


class VoiceModelOption(BaseModel):
    id: str
    label: str
    is_free: bool = False
    quota_total: int | None = None
    quota_used: int = 0
    quota_remaining: int | None = None
    quota_reset_policy: str | None = None
    quota_expires_at: datetime | None = None
    quota_exhausted: bool = False


class VoiceProfileItem(BaseModel):
    id: UUID
    model_id: str
    name: str
    status: VoiceStatus
    is_local: bool = False


class VoiceConfig(BaseModel):
    asr_models: list[VoiceModelOption]
    tts_models: list[VoiceModelOption]
    voices: list[VoiceProfileItem]
    system_voices: list[VoiceModelOption]


class Transcription(BaseModel):
    text: str


class BargeInResponse(BaseModel):
    action: BargeInAction
    text: str
    reason: str


class VoiceRequest(BaseModel):
    voice_id: UUID


class VoiceDeleteRequest(VoiceRequest):
    local_only: StrictBool = False


class VoiceDeleteResponse(OkResponse):
    remote_deleted: bool


class PlaybackRequest(BaseModel):
    voice_id: UUID | None = None
    system_model_id: ModelId | None = None
    speed: float = Field(default=1.0, ge=VOICE_SPEED_MIN, le=VOICE_SPEED_MAX)
    text: str | None = Field(default=None, max_length=300)

    @model_validator(mode="after")
    def validate_target(self) -> "PlaybackRequest":
        if (self.voice_id is None) == (self.system_model_id is None):
            raise ValueError("请选择一个私有音色或系统音色")
        return self


class WebRtcStatusResponse(BaseModel):
    enabled: bool
    url: str | None = None
    reason: str | None = None


class WebRtcSessionRequest(BaseModel):
    thread_id: str | None = None
    asr_model_id: str | None = None
    voice_id: str | None = None
    system_model_id: str | None = None
    speed: float = Field(default=1.0, ge=VOICE_SPEED_MIN, le=VOICE_SPEED_MAX)
    kb_ids: list[str] | None = None
    models: dict[str, str] | None = None
    client_asr: bool = False
    client_tts: bool = False


class WebRtcSessionResponse(BaseModel):
    url: str
    room: str
    token: str
    identity: str
