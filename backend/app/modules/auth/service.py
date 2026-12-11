# 认证服务编排登录、邮箱验证码发送及注册。密码加解密与历史哈希校验交给受并发限制的线程，HTTP 异步循环负责其余流程。

from anyio import CapacityLimiter, to_thread
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError, ForbiddenError
from app.core.logging import get_logger
from app.core.security import hash_password, is_reversible_password, verify_password
from app.infra.mail import (
    EMAIL_CODE_COOLDOWN_SECONDS,
    EMAIL_CODE_TTL_SECONDS,
    dispatch_mail_from_pool,
    ensure_email_code_not_in_cooldown,
    generate_email_code,
    normalize_email,
    store_email_code,
    verify_and_consume_email_code,
)
from app.infra.system_settings import is_registration_enabled

from .exceptions import InvalidCredentialsError, UsernameAlreadyExistsError
from .repository import AuthRepository
from .schemas import (
    AvailabilityCheckResponse,
    LoginRequest,
    RegisterRequest,
    SendEmailCodeRequest,
    SendEmailCodeResponse,
    UserInfo,
)
from .sessions import AuthSessions, IssuedSession

logger = get_logger(__name__)
_password_limiter = CapacityLimiter(2)
_dummy_password_hash: str | None = None


def _get_dummy_password_hash() -> str:
    global _dummy_password_hash
    if _dummy_password_hash is None:
        _dummy_password_hash = hash_password("dummy-timing-guard-password")
    return _dummy_password_hash


class AuthService:
    """认证应用服务层：编排邮箱验证码、注册、登录与 JWT 签发流程"""

    def __init__(self, session: AsyncSession) -> None:
        self.sessions = AuthSessions(session)
        self.repo = AuthRepository(session)

    async def check_availability(
        self,
        *,
        username: str | None = None,
        email: str | None = None,
    ) -> AvailabilityCheckResponse:
        """实时校验用户名或邮箱是否可供注册（不暴露账户其他元数据）。"""
        username_available: bool | None = None
        email_available: bool | None = None

        if username is not None:
            trimmed = username.strip()
            if len(trimmed) >= 2:
                username_available = (await self.repo.get_by_username(trimmed)) is None

        if email is not None:
            trimmed_email = email.strip().lower()
            if "@" in trimmed_email and len(trimmed_email) >= 5:
                email_available = (await self.repo.get_by_email(trimmed_email)) is None

        return AvailabilityCheckResponse(
            username_available=username_available,
            email_available=email_available,
        )

    async def send_register_email_code(self, request: SendEmailCodeRequest) -> SendEmailCodeResponse:
        if not await is_registration_enabled(self.repo.session):
            raise ForbiddenError("当前已关闭新用户注册", code="REGISTRATION_DISABLED")

        email = normalize_email(request.email)
        if await self.repo.get_by_email(email) is not None:
            raise ConflictError("该邮箱已被注册", code="EMAIL_ALREADY_EXISTS")

        await ensure_email_code_not_in_cooldown(email, purpose="register")
        code = generate_email_code()
        ttl_minutes = EMAIL_CODE_TTL_SECONDS // 60
        subject = "Universal Agent 注册验证码"
        body_text = (
            f"您好，\n\n"
            f"您正在注册 Universal Agent 账号，本次邮箱验证码为：{code}\n"
            f"验证码在 {ttl_minutes} 分钟内有效，请勿向他人泄露。\n\n"
            f"如非本人操作，请忽略此邮件。"
        )
        await dispatch_mail_from_pool(self.repo.session, to_email=email, subject=subject, body_text=body_text)
        await store_email_code(email, code, purpose="register")
        return SendEmailCodeResponse(cooldown_seconds=EMAIL_CODE_COOLDOWN_SECONDS)

    async def register(self, request: RegisterRequest) -> UserInfo:
        """注册新用户：校验注册开关 → 邮箱验证码 → 查重 → 可逆加密 → 落库返回安全视图"""
        if not await is_registration_enabled(self.repo.session):
            raise ForbiddenError("当前已关闭新用户注册", code="REGISTRATION_DISABLED")

        username = request.username.strip()
        email = normalize_email(request.email)

        if await self.repo.get_by_username(username) is not None:
            logger.warning("用户注册冲突：用户名已存在", username=username)
            raise UsernameAlreadyExistsError()
        if await self.repo.get_by_email(email) is not None:
            logger.warning("用户注册冲突：邮箱已存在", email=email)
            raise ConflictError("该邮箱已被注册", code="EMAIL_ALREADY_EXISTS")

        await verify_and_consume_email_code(email, request.email_code, purpose="register")

        user = await self.repo.create_user(
            username=username,
            email=email,
            password_hash=await to_thread.run_sync(hash_password, request.password, limiter=_password_limiter),
        )
        logger.info("新用户注册成功", user_id=user.id, username=user.username, email=user.email)
        return UserInfo.model_validate(user)

    async def login(
        self,
        request: LoginRequest,
        *,
        ip_address: str | None = None,
        user_agent: str | None = None,
    ) -> IssuedSession:
        """验证账号（支持用户名或邮箱）和口令，历史不可逆哈希登录成功后自动升级为可逆密文，再创建可撤销会话"""
        username = request.username.strip()
        user = await self.repo.get_by_username(username)
        if user is None and "@" in username:
            user = await self.repo.get_by_email(username.lower())
        if user is None or user.status != "active":
            await to_thread.run_sync(
                verify_password, request.password, _get_dummy_password_hash(), limiter=_password_limiter,
            )
            raise InvalidCredentialsError()
        matches = await to_thread.run_sync(
            verify_password, request.password, user.password_hash, limiter=_password_limiter,
        )
        if not matches:
            logger.warning("用户登录失败：凭证无效或账号已禁用", username=username)
            raise InvalidCredentialsError()

        if not is_reversible_password(user.password_hash):
            upgraded = await to_thread.run_sync(hash_password, request.password, limiter=_password_limiter)
            await self.repo.update_password_hash(user, upgraded)

        issued = await self.sessions.create(user, ip_address=ip_address, user_agent=user_agent)
        logger.info("用户登录成功", user_id=user.id, username=user.username)
        return issued
