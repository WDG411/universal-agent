# 系统控制台请求与响应模型。

from datetime import datetime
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
