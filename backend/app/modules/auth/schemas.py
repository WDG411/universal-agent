# 认证请求和响应字段与前端协议配对。用户视图只暴露用于会话展示的账户信息。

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

    # 允许直接从 SQLAlchemy ORM 对象属性转换（UserInfo.model_validate(user)）
    model_config = ConfigDict(from_attributes=True)

    # 用户主键 ID
    id: int
    # 用户名
    username: str
    # 注册时间（可选）
    created_at: datetime | None = None


class LoginResponse(BaseModel):
    """登录成功响应体"""

    # JWT 访问令牌字符串
    access_token: str
    # 令牌类型，固定为 bearer（对应 Authorization: Bearer <token>）
    token_type: str = "bearer"
    # 当前登录用户基本信息
    user: UserInfo
