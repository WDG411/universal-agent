# 系统控制台请求与响应模型。

from datetime import datetime
from uuid import UUID
from typing import Literal

from pydantic import BaseModel, ConfigDict, Field

from app.common.schemas import OkResponse

UserStatus = Literal["active", "disabled"]


class ConsoleUserItem(BaseModel):
    model_config = ConfigDict(from_attributes=True)

    id: int
    username: str
    status: UserStatus
    roles: list[str] = Field(default_factory=list)
    active_sessions: int = 0
    created_at: datetime


class SetUserStatusRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    user_id: int = Field(gt=0)
    status: UserStatus


class RevokeUserSessionsRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    user_id: int = Field(gt=0)


class RevokeSessionsResponse(OkResponse):
    revoked_sessions: int = 0


class ManagedApiItem(BaseModel):
    key: str
    method: Literal["GET", "POST"]
    path: str
    name: str
    description: str
    enabled: bool
    updated_at: datetime | None = None


class ToggleManagedApiRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    key: str = Field(min_length=1, max_length=80)
    enabled: bool


AnnouncementLevel = Literal["info", "warning", "important"]


class AnnouncementItem(BaseModel):
    model_config = ConfigDict(from_attributes=True)

    id: UUID
    title: str
    content: str
    level: AnnouncementLevel
    published: bool
    created_at: datetime
    updated_at: datetime


class CreateAnnouncementRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    title: str = Field(min_length=1, max_length=120)
    content: str = Field(min_length=1, max_length=4000)
    level: AnnouncementLevel = "info"
    published: bool = False


class UpdateAnnouncementRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: UUID
    title: str = Field(min_length=1, max_length=120)
    content: str = Field(min_length=1, max_length=4000)
    level: AnnouncementLevel = "info"
    published: bool = False


class ToggleAnnouncementRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: UUID
    published: bool


class DeleteAnnouncementRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: UUID
