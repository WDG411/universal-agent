from typing import Literal
from uuid import UUID

from pydantic import BaseModel, Field, StrictBool

from app.common.schemas import OkResponse

VoiceStatus = Literal["pending", "ready", "failed"]


class VoiceModelOption(BaseModel):
    id: str
    label: str


class VoiceProfileItem(BaseModel):
    id: UUID
    model_id: str
    name: str
    status: VoiceStatus


class VoiceConfig(BaseModel):
    asr_models: list[VoiceModelOption]
    tts_models: list[VoiceModelOption]
    voices: list[VoiceProfileItem]


class Transcription(BaseModel):
    text: str


class VoiceRequest(BaseModel):
    voice_id: UUID


class VoiceDeleteRequest(VoiceRequest):
    local_only: StrictBool = False


class VoiceDeleteResponse(OkResponse):
    remote_deleted: bool


class SynthesizeRequest(VoiceRequest):
    thread_id: UUID
    message_id: str = Field(min_length=1, max_length=255)
