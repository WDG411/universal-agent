# 登录签发 JWT 与 HttpOnly 刷新 Cookie。刷新和登出均在同源认证边界执行。

from datetime import datetime, timezone  # 将 Cookie 寿命限制为会话剩余时间。

from fastapi import APIRouter, Depends, Request, Response  # 读写可信请求头、Cookie 和响应。
from sqlalchemy.ext.asyncio import AsyncSession  # 在请求作用域使用数据库连接。

from app.common.schemas import OkResponse  # 登出返回统一成功结构。
from app.core.config import settings  # 获取来源、Cookie 和限流配置。
from app.core.exceptions import ForbiddenError  # 拒绝外部来源使用认证 Cookie。
from app.infra.database import get_session  # 认证使用短事务。
from app.infra.redis import enforce_rate_limit  # 密码校验前检查共享额度。

from .deps import get_current_user  # 普通 Bearer 鉴权。
from .models import User  # 公开响应转换前的账号实体。
from .schemas import LoginRequest, LoginResponse, RegisterRequest, RegistrationStatusResponse, UserInfo
from app.modules.console.repository import is_registration_enabled  # 认证请求和响应协议。
from .service import AuthService  # 复用密码和账号流程。
from .sessions import IssuedSession  # 写入认证 Cookie 所需凭证。

router = APIRouter(prefix="/api/auth", tags=["鉴权"])  # 认证接口统一使用 RPC 路径。
_REFRESH_COOKIE = "agent_refresh"  # 浏览器通过 Cookie 向认证路径提供刷新凭证。
_COOKIE_PATH = "/api/auth"  # Cookie 无需随业务请求传输。


def get_auth_service(session: AsyncSession = Depends(get_session)) -> AuthService:  # 为当前 HTTP 请求创建认证服务。
    return AuthService(session)  # 与会话操作共用事务。


def _check_origin(request: Request) -> None:  # Cookie 认证仅信任本站及配置允许的浏览器来源。
    origin = request.headers.get("origin")  # 读取浏览器的来源标识。
    same_origin = f"{request.url.scheme}://{request.url.netloc}"  # 部署反向代理可通过受信配置保留外部 URL。
    if origin is not None and origin != same_origin and origin not in settings.app.cors_origins:  # 拒绝来源跨站提交。
        raise ForbiddenError("认证请求来源不受信任")  # 统一返回 403。


def _secure_cookie() -> bool:  # 本地 HTTP 调试允许显式配置，生产默认要求 HTTPS。
    config = settings.jwt.secure_cookie  # 取部署侧覆盖值。
    return not settings.app.debug if config is None else config  # 按环境决定 Secure 属性。


def _set_refresh(response: Response, issued: IssuedSession) -> LoginResponse:  # 公开响应与刷新凭证分开传输。
    remaining = max(1, int((issued.expires_at - datetime.now(timezone.utc)).total_seconds()))  # 使用家族剩余时间。
    response.headers["Cache-Control"] = "no-store"  # 认证响应禁止缓存。
    response.set_cookie(  # 刷新明文只进入 HttpOnly Cookie。
        _REFRESH_COOKIE, issued.refresh_token, max_age=remaining, path=_COOKIE_PATH,  # 限定作用域与寿命。
        httponly=True, secure=_secure_cookie(), samesite="strict",  # 限制脚本读取和跨站携带。
    )  # 结束 Cookie 设置。
    return issued.response  # JSON 仅包含短期 JWT 和用户字段。


@router.get("/registration-status", response_model=RegistrationStatusResponse, summary="查询是否开放新用户注册")
async def registration_status(session: AsyncSession = Depends(get_session)) -> RegistrationStatusResponse:
    return RegistrationStatusResponse(registration_enabled=await is_registration_enabled(session))


@router.post("/register", response_model=UserInfo, summary="注册新用户")  # 公开创建账户接口。
async def register(request: RegisterRequest, service: AuthService = Depends(get_auth_service)) -> UserInfo:  # 验证注册请求。
    return await service.register(request)  # 按原有语义创建账户。


@router.post("/login", response_model=LoginResponse, summary="登录并创建双令牌会话")  # 校验账号与密码。
async def login(  # 密码和会话签发共用一个短请求事务。
    payload: LoginRequest, request: Request, response: Response,  # 读取用户名并设置浏览器 Cookie。
    service: AuthService = Depends(get_auth_service),  # 使用登录业务服务。
) -> LoginResponse:  # 保留公开登录 DTO。
    _check_origin(request)  # 防止第三方页面注入登录会话。
    source = request.client.host if request.client else "unknown"  # 以受信连接的客户端地址限流。
    await enforce_rate_limit("login-source", source, settings.redis.login_per_minute * 5)  # 限制同一来源遍历大量账号。
    await enforce_rate_limit("login-account", payload.username.casefold(), settings.redis.login_per_minute)  # 并发来源共用账号额度。
    return _set_refresh(response, await service.login(payload))  # 原子签发成功后写 Cookie。


@router.post("/refresh", response_model=LoginResponse, summary="轮换刷新令牌")  # 使用当前 Cookie 换发 JWT。
async def refresh(request: Request, response: Response, service: AuthService = Depends(get_auth_service)) -> LoginResponse:  # 只向可信浏览器签发。
    _check_origin(request)  # 阻止其他来源使用 Cookie 触发轮换。
    issued = await service.sessions.rotate(request.cookies.get(_REFRESH_COOKIE))  # 在数据库锁内消耗旧凭证。
    return _set_refresh(response, issued)  # 设置新凭证与短期 JWT。


@router.post("/logout", response_model=OkResponse, summary="主动撤销当前登录会话")  # 服务器端退出。
async def logout(request: Request, response: Response, service: AuthService = Depends(get_auth_service)) -> OkResponse:  # 以 Cookie 识别需要撤销的会话。
    _check_origin(request)  # 保护注销操作。
    await service.sessions.logout(request.cookies.get(_REFRESH_COOKIE))  # 先持久撤销并通知长连接。
    response.delete_cookie(_REFRESH_COOKIE, path=_COOKIE_PATH, httponly=True, secure=_secure_cookie(), samesite="strict")  # 清除同一路径的凭证。
    return OkResponse()  # 重复登出同样返回成功。


@router.get("/me", response_model=UserInfo, summary="获取当前登录用户")  # 对当前可撤销会话鉴权。
async def get_me(user: User = Depends(get_current_user)) -> UserInfo:  # 只投影公开身份字段。
    return UserInfo.model_validate(user)  # 供前端从旧访问令牌恢复登录状态。
