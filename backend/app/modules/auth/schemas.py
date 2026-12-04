# 认证请求和响应字段与前端协议配对。用户视图暴露账号基本信息及实时 RBAC 角色与权限码。

from datetime import datetime
from typing import Annotated

from pydantic import BaseModel, ConfigDict, Field, StringConstraints

TrimmedUsername = Annotated[str, StringConstraints(strip_whitespace=True, min_length=2, max_length=80)]


class RegisterRequest(BaseModel):
    """用户注册请求体"""

    username: TrimmedUsername
    password: str = Field(min_length=6, max_length=128)


class LoginRequest(BaseModel):
    """用户登录请求体"""

    username: TrimmedUsername
    password: str = Field(min_length=1, max_length=128)


class UserInfo(BaseModel):
    """对外暴露的用户安全视图（不包含 password_hash）"""

    model_config = ConfigDict(from_attributes=True)

    id: int
    username: str
    roles: list[str] = Field(default_factory=list)
    permissions: list[str] = Field(default_factory=list)
    created_at: datetime | None = None


class LoginResponse(BaseModel):
    """登录成功响应体"""

    access_token: str
    token_type: str = "bearer"
    user: UserInfo


class RegistrationStatusResponse(BaseModel):
    registration_enabled: bool
