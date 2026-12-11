# 登录签发 JWT 与 HttpOnly 刷新 Cookie。刷新和登出均在同源认证边界执行。

from datetime import datetime, timezone
import ipaddress

from fastapi import APIRouter, Depends, Query, Request, Response
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.config import settings
from app.core.exceptions import ForbiddenError
from app.infra.database import get_session
from app.infra.redis import enforce_rate_limit
from app.infra.system_settings import is_registration_enabled

from .deps import get_current_user
from .models import User
from .schemas import (
    AvailabilityCheckResponse,
    LoginRequest,
    LoginResponse,
    RegisterRequest,
    RegistrationStatusResponse,
    SendEmailCodeRequest,
    SendEmailCodeResponse,
    UserInfo,
)
from .service import AuthService
from .sessions import IssuedSession

router = APIRouter(prefix="/api/auth", tags=["鉴权"])
_REFRESH_COOKIE = "agent_refresh"
_COOKIE_PATH = "/api/auth"


def get_auth_service(session: AsyncSession = Depends(get_session)) -> AuthService:
    return AuthService(session)


def _check_origin(request: Request) -> None:
    origin = request.headers.get("origin")
    same_origin = f"{request.url.scheme}://{request.url.netloc}"
    if origin is not None and origin != same_origin and origin not in settings.app.cors_origins:
        raise ForbiddenError("认证请求来源不受信任")


_TRUSTED_PROXY_NETWORKS = (
    ipaddress.ip_network("10.0.0.0/8"),
    ipaddress.ip_network("172.16.0.0/12"),
    ipaddress.ip_network("192.168.0.0/16"),
    ipaddress.ip_network("fc00::/7"),
)


def _is_trusted_proxy(host: str | None) -> bool:
    if not host:
        return False
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return False
    return ip.is_loopback or any(ip in net for net in _TRUSTED_PROXY_NETWORKS)


def _client_ip(request: Request) -> str | None:
    """统一客户端真实 IP 提取：仅在直连来源为可信反代（回环/私网）时采信反代头，防止直连伪造 X-Forwarded-For。"""
    peer_host = request.client.host if request.client else None
    if _is_trusted_proxy(peer_host):
        real_ip = (request.headers.get("x-real-ip") or "").strip()
        if real_ip:
            return real_ip
        forwarded = request.headers.get("x-forwarded-for")
        if forwarded:
            parts = [item.strip() for item in forwarded.split(",") if item.strip()]
            if parts:
                return parts[-1]
    return peer_host


def _rate_limit_source(request: Request) -> str:
    return _client_ip(request) or "unknown"


def _secure_cookie() -> bool:
    config = settings.jwt.secure_cookie
    return not settings.app.debug if config is None else config


def _set_refresh(response: Response, issued: IssuedSession) -> LoginResponse:
    remaining = max(1, int((issued.expires_at - datetime.now(timezone.utc)).total_seconds()))
    response.headers["Cache-Control"] = "no-store"
    response.set_cookie(
        _REFRESH_COOKIE, issued.refresh_token, max_age=remaining, path=_COOKIE_PATH,
        httponly=True, secure=_secure_cookie(), samesite="strict",
    )
    return issued.response


@router.get("/registration-status", response_model=RegistrationStatusResponse, summary="查询是否开放新用户注册")
async def registration_status(session: AsyncSession = Depends(get_session)) -> RegistrationStatusResponse:
    return RegistrationStatusResponse(registration_enabled=await is_registration_enabled(session))


@router.get("/check-availability", response_model=AvailabilityCheckResponse, summary="注册前实时校验用户名或邮箱是否可用")
async def check_availability(
    request: Request,
    username: str | None = Query(default=None, max_length=80),
    email: str | None = Query(default=None, max_length=255),
    service: AuthService = Depends(get_auth_service),
) -> AvailabilityCheckResponse:
    await enforce_rate_limit("auth-availability-source", _rate_limit_source(request), 60)
    return await service.check_availability(username=username, email=email)


@router.post("/send-email-code", response_model=SendEmailCodeResponse, summary="发送注册邮箱验证码")
async def send_email_code(
    payload: SendEmailCodeRequest,
    request: Request,
    service: AuthService = Depends(get_auth_service),
) -> SendEmailCodeResponse:
    await enforce_rate_limit("email-code-source", _rate_limit_source(request), 10)
    return await service.send_register_email_code(payload)


@router.post("/register", response_model=UserInfo, summary="注册新用户")
async def register(
    payload: RegisterRequest,
    request: Request,
    service: AuthService = Depends(get_auth_service),
) -> UserInfo:
    await enforce_rate_limit("register-source", _rate_limit_source(request), 10)
    return await service.register(payload)


@router.post("/login", response_model=LoginResponse, summary="登录并创建双令牌会话")
async def login(
    payload: LoginRequest, request: Request, response: Response,
    service: AuthService = Depends(get_auth_service),
) -> LoginResponse:
    _check_origin(request)
    await enforce_rate_limit("login-source", _rate_limit_source(request), settings.redis.login_per_minute * 5)
    await enforce_rate_limit("login-account", payload.username.casefold(), settings.redis.login_per_minute)
    return _set_refresh(
        response,
        await service.login(
            payload,
            ip_address=_client_ip(request),
            user_agent=request.headers.get("user-agent"),
        ),
    )


@router.post("/refresh", response_model=LoginResponse, summary="轮换刷新令牌")
async def refresh(request: Request, response: Response, service: AuthService = Depends(get_auth_service)) -> LoginResponse:
    _check_origin(request)
    await enforce_rate_limit("auth-refresh-source", _rate_limit_source(request), 60)
    issued = await service.sessions.rotate(
        request.cookies.get(_REFRESH_COOKIE),
        ip_address=_client_ip(request),
        user_agent=request.headers.get("user-agent"),
    )
    return _set_refresh(response, issued)


@router.post("/logout", response_model=OkResponse, summary="主动撤销当前登录会话")
async def logout(request: Request, response: Response, service: AuthService = Depends(get_auth_service)) -> OkResponse:
    _check_origin(request)
    await enforce_rate_limit("auth-logout-source", _rate_limit_source(request), 60)
    await service.sessions.logout(request.cookies.get(_REFRESH_COOKIE))
    response.delete_cookie(_REFRESH_COOKIE, path=_COOKIE_PATH, httponly=True, secure=_secure_cookie(), samesite="strict")
    return OkResponse()


@router.get("/me", response_model=UserInfo, summary="获取当前登录用户")
async def get_me(user: User = Depends(get_current_user)) -> UserInfo:
    return UserInfo.model_validate(user)
