# 导入 datetime 标注创建时间字段
from datetime import datetime

# 导入 Pydantic 模型基类、配置字典与字段校验器
from pydantic import BaseModel, ConfigDict, Field


class RegisterRequest(BaseModel):
    """用户注册请求体"""

    # 用户名：限制 2~80 字符
    username: str = Field(min_length=2, max_length=80)
    # 登录密码：限制 6~128 字符
    password: str = Field(min_length=6, max_length=128)


class LoginRequest(BaseModel):
    """用户登录请求体"""

    # 用户名：至少 2 字符
    username: str = Field(min_length=2, max_length=80)
    # 登录密码：至少 1 字符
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
