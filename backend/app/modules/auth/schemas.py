# 认证请求和响应字段与前端协议配对。用户视图只暴露用于会话展示的账户信息。

from datetime import datetime  # 读取或表示带时间信息的业务值。
from typing import Annotated  # 引入 Annotated，供下文使用。

from pydantic import BaseModel, ConfigDict, Field, StringConstraints  # 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。

TrimmedUsername = Annotated[str, StringConstraints(strip_whitespace=True, min_length=2, max_length=80)]  # 设置TrimmedUsername。


class RegisterRequest(BaseModel):  # 定义 RegisterRequest 的数据结构与行为。
    """用户注册请求体"""

    username: TrimmedUsername  # 声明username的类型约束。
    password: str = Field(min_length=6, max_length=128)  # 为password声明字段约束、默认值或环境别名。


class LoginRequest(BaseModel):  # 定义 LoginRequest 的数据结构与行为。
    """用户登录请求体"""

    username: TrimmedUsername  # 声明username的类型约束。
    password: str = Field(min_length=1, max_length=128)  # 为password声明字段约束、默认值或环境别名。


class UserInfo(BaseModel):  # 定义 UserInfo 的数据结构与行为。
    """对外暴露的用户安全视图（不包含 password_hash）"""

    # 允许直接从 SQLAlchemy ORM 对象属性转换（UserInfo.model_validate(user)）
    model_config = ConfigDict(from_attributes=True)  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。

    # 用户主键 ID
    id: int  # 声明id的类型约束。
    # 用户名
    username: str  # 声明username的类型约束。
    # 注册时间（可选）
    created_at: datetime | None = None  # 设置created_at并声明其类型。


class LoginResponse(BaseModel):  # 定义 LoginResponse 的数据结构与行为。
    """登录成功响应体"""

    # JWT 访问令牌字符串
    access_token: str  # 声明access_token的类型约束。
    # 令牌类型，固定为 bearer（对应 Authorization: Bearer <token>）
    token_type: str = "bearer"  # 设置token_type并声明其类型。
    # 当前登录用户基本信息
    user: UserInfo  # 声明user的类型约束。
