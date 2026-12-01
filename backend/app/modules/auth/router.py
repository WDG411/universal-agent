# 公开登录与注册入口，并提供带 Bearer 鉴权的当前用户查询。

from fastapi import APIRouter, Depends
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.database import get_session

from .deps import get_current_user
from .models import User
from .schemas import LoginRequest, LoginResponse, RegisterRequest, UserInfo
from .service import AuthService

router = APIRouter(prefix="/api/auth", tags=["鉴权"])


def get_auth_service(session: AsyncSession = Depends(get_session)) -> AuthService:
    return AuthService(session)


@router.post("/register", response_model=UserInfo, summary="注册新用户")
async def register(
    request: RegisterRequest,
    service: AuthService = Depends(get_auth_service),
) -> UserInfo:
    return await service.register(request)


@router.post("/login", response_model=LoginResponse, summary="登录获取 JWT")
async def login(
    request: LoginRequest,
    service: AuthService = Depends(get_auth_service),
) -> LoginResponse:
    return await service.login(request)


@router.get("/me", response_model=UserInfo, summary="获取当前登录用户")
async def get_me(current_user: User = Depends(get_current_user)) -> UserInfo:
    return UserInfo.model_validate(current_user)
