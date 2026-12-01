# 公开登录与注册入口，并提供带 Bearer 鉴权的当前用户查询。

from fastapi import APIRouter, Depends  # 按业务模块组织 FastAPI 路由，并让框架注入鉴权、数据库或资源依赖。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.infra.database import get_session  # 取得请求级数据库会话。

from .deps import get_current_user  # 引入 get_current_user，供下文使用。
from .models import User  # 引入 User，供下文使用。
from .schemas import LoginRequest, LoginResponse, RegisterRequest, UserInfo  # 引入供本文件共用的 LoginRequest、LoginResponse、RegisterRequest、UserInfo。
from .service import AuthService  # 引入 AuthService，供下文使用。

router = APIRouter(prefix="/api/auth", tags=["鉴权"])  # 创建 APIRouter 实例，结果存入router。


def get_auth_service(session: AsyncSession = Depends(get_session)) -> AuthService:  # 声明 get_auth_service 入口，具体输入和返回值由签名约束。
    return AuthService(session)  # 返回创建 AuthService 实例。


@router.post("/register", response_model=UserInfo, summary="注册新用户")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def register(  # 注册框架识别的处理实现。
    request: RegisterRequest,  # 传入当前请求。
    service: AuthService = Depends(get_auth_service),  # 接收参数 service，类型由签名约束。
) -> UserInfo:  # 使用UserInfo作为当前表达式的输入。
    return await service.register(request)  # 返回等待注册框架识别的处理实现。


@router.post("/login", response_model=LoginResponse, summary="登录获取 JWT")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def login(  # 声明异步 login 入口，具体输入和返回值由签名约束。
    request: LoginRequest,  # 传入当前请求。
    service: AuthService = Depends(get_auth_service),  # 接收参数 service，类型由签名约束。
) -> LoginResponse:  # 使用LoginResponse作为当前表达式的输入。
    return await service.login(request)  # 返回等待login 的结果。


@router.get("/me", response_model=UserInfo, summary="获取当前登录用户")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def get_me(current_user: User = Depends(get_current_user)) -> UserInfo:  # 声明异步 get_me 入口，具体输入和返回值由签名约束。
    return UserInfo.model_validate(current_user)  # 返回校验并构造数据模型。
