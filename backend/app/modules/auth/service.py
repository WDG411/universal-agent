from anyio import CapacityLimiter, to_thread
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger
from app.core.security import create_access_token, hash_password, verify_password

from .exceptions import InvalidCredentialsError, UsernameAlreadyExistsError
from .repository import AuthRepository
from .schemas import LoginRequest, LoginResponse, RegisterRequest, UserInfo

logger = get_logger(__name__)
# 每次 Argon2 运算都需要独立的内存工作区。
_password_limiter = CapacityLimiter(2)


class AuthService:
    """认证应用服务层：编排注册、登录与 JWT 签发流程"""

    def __init__(self, session: AsyncSession) -> None:
        self.repo = AuthRepository(session)

    async def register(self, request: RegisterRequest) -> UserInfo:
        """注册新用户：查重 → Argon2 哈希 → 落库返回安全视图"""
        username = request.username.strip()
        existing = await self.repo.get_by_username(username)
        if existing is not None:
            logger.warning("用户注册冲突：用户名已存在", username=username)
            raise UsernameAlreadyExistsError()

        user = await self.repo.create_user(
            username=username,
            password_hash=await to_thread.run_sync(hash_password, request.password, limiter=_password_limiter),
        )
        logger.info("新用户注册成功", user_id=user.id, username=user.username)
        return UserInfo.model_validate(user)

    async def login(self, request: LoginRequest) -> LoginResponse:
        """校验用户名密码并签发 JWT Access Token"""
        username = request.username.strip()
        user = await self.repo.get_by_username(username)
        if user is None or user.status != "active":
            raise InvalidCredentialsError()
        matches = await to_thread.run_sync(
            verify_password, request.password, user.password_hash, limiter=_password_limiter,
        )
        if not matches:
            logger.warning("用户登录失败：凭证无效或账号已禁用", username=username)
            raise InvalidCredentialsError()

        token = create_access_token(user_id=user.id, username=user.username)
        logger.info("用户登录成功", user_id=user.id, username=user.username)
        return LoginResponse(
            access_token=token,
            user=UserInfo.model_validate(user),
        )
