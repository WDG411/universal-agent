# 系统控制台请求与响应模型。

from datetime import datetime
from typing import Literal
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field


UserStatus = Literal["active", "disabled"]
AnnouncementLevel = Literal["info", "warning", "important"]


class ConsoleUserItem(BaseModel):
    model_config = ConfigDict(from_attributes=True)

    id: int
    username: str
    status: UserStatus
    role: str
    roles: list[str]
    active_sessions: int
    created_at: datetime


class UpdateUserRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    user_id: int = Field(gt=0)
    username: str = Field(min_length=2, max_length=80)
    role_code: str = Field(min_length=2, max_length=40)
    status: UserStatus
    password: str | None = Field(default=None, min_length=6, max_length=128)


class SetUserStatusRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    user_id: int = Field(gt=0)
    status: UserStatus


class RevokeUserSessionsRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    user_id: int = Field(gt=0)


class RevokeSessionsResponse(BaseModel):
    ok: bool = True
    revoked_sessions: int


class SetUserRolesRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    user_id: int = Field(gt=0)
    role_codes: list[str] = Field(min_length=1, max_length=20)


class PermissionItem(BaseModel):
    code: str
    group: str
    description: str


class RoleItem(BaseModel):
    code: str
    name: str
    description: str
    is_system: bool
    permissions: list[str]
    user_count: int
    created_at: datetime


class CreateRoleRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    code: str = Field(min_length=2, max_length=40, pattern=r"^[a-z][a-z0-9_-]{1,39}$")
    name: str = Field(min_length=1, max_length=80)
    description: str = Field(default="", max_length=255)
    permissions: list[str] = Field(default_factory=list, max_length=64)


class UpdateRoleRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    code: str = Field(min_length=2, max_length=40)
    name: str = Field(min_length=1, max_length=80)
    description: str = Field(default="", max_length=255)
    permissions: list[str] = Field(default_factory=list, max_length=64)


class DeleteRoleRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    code: str = Field(min_length=2, max_length=40)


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
