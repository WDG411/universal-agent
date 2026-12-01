# 认证服务编排登录及注册。CPU 密集的 Argon2 校验交给受并发限制的线程，HTTP 异步循环负责其余流程。

from anyio import CapacityLimiter, to_thread  # 引入供本文件共用的 CapacityLimiter、to_thread。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.core.logging import get_logger  # 获取结构化日志器。
# 引入供本文件共用的 create_access_token、hash_password、verify_password。
from app.core.security import create_access_token, hash_password, verify_password

from .exceptions import InvalidCredentialsError, UsernameAlreadyExistsError  # 引入供本文件共用的 InvalidCredentialsError、UsernameAlreadyExistsError。
from .repository import AuthRepository  # 引入 AuthRepository，供下文使用。
from .schemas import LoginRequest, LoginResponse, RegisterRequest, UserInfo  # 引入供本文件共用的 LoginRequest、LoginResponse、RegisterRequest、UserInfo。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
# 每次 Argon2 运算都需要独立的内存工作区。
_password_limiter = CapacityLimiter(2)  # 创建 CapacityLimiter 实例，结果存入_password_limiter。
_dummy_password_hash: str | None = None  # 设置_dummy_password_hash并声明其类型。


# 为用户不存在的分支准备固定的校验目标，使失败路径仍执行密码验证。
def _get_dummy_password_hash() -> str:  # 为用户不存在的分支准备固定的校验目标，使失败路径仍执行密码验证。
    global _dummy_password_hash  # 补全当前多行表达式的组成项。
    if _dummy_password_hash is None:  # 仅当条件成立时执行：_dummy_password_hash指向空值。
        _dummy_password_hash = hash_password("dummy-timing-guard-password")  # hash_password 的结果，结果存入_dummy_password_hash。
    return _dummy_password_hash  # 返回_dummy_password_hash。


class AuthService:  # 定义 AuthService 的数据结构与行为。
    """认证应用服务层：编排注册、登录与 JWT 签发流程"""

    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.repo = AuthRepository(session)  # 创建 AuthRepository 实例，结果存入self.repo。

    # 核验用户名可用后哈希并落库，返回公开账号字段。
    async def register(self, request: RegisterRequest) -> UserInfo:  # 核验用户名可用后哈希并落库，返回公开账号字段。
        """注册新用户：查重 → Argon2 哈希 → 落库返回安全视图"""
        username = request.username.strip()  # 清理边缘的字符，结果存入username。
        existing = await self.repo.get_by_username(username)  # 等待读取 by_username，结果存入existing。
        if existing is not None:  # 仅当条件成立时执行：existing不指向空值。
            logger.warning("用户注册冲突：用户名已存在", username=username)  # 记录需要排查的情况。
            raise UsernameAlreadyExistsError()  # 抛出创建 UsernameAlreadyExistsError 实例，交由上层处理。

        user = await self.repo.create_user(  # 等待组装 user，结果存入user。
            username=username,  # 为调用传入 username。
            password_hash=await to_thread.run_sync(hash_password, request.password, limiter=_password_limiter),  # 为调用传入 limiter。
        )  # 结束 self.repo.create_user 的参数列表。
        logger.info("新用户注册成功", user_id=user.id, username=user.username)  # 记录关键运行进展。
        return UserInfo.model_validate(user)  # 返回校验并构造数据模型。

    # 账号可用且密码正确才签发 JWT；各种凭证失败统一走错误映射。
    async def login(self, request: LoginRequest) -> LoginResponse:  # 账号可用且密码正确才签发 JWT；各种凭证失败统一走错误映射。
        """校验用户名密码并签发 JWT Access Token"""
        username = request.username.strip()  # 清理边缘的字符，结果存入username。
        user = await self.repo.get_by_username(username)  # 等待读取 by_username，结果存入user。
        if user is None or user.status != "active":  # 仅当条件成立时执行：user指向空值或当前状态不同于「active」。
            # 恒定耗时防护：用户不存在时同样执行一次 Argon2 校验，防止计时枚举用户名
            await to_thread.run_sync(  # 等待run_sync 的结果完成。
                verify_password, request.password, _get_dummy_password_hash(), limiter=_password_limiter,  # 为调用传入 limiter。
            )  # 结束 to_thread.run_sync 的参数列表。
            raise InvalidCredentialsError()  # 抛出创建 InvalidCredentialsError 实例，交由上层处理。
        matches = await to_thread.run_sync(  # 等待run_sync 的结果，结果存入matches。
            verify_password, request.password, user.password_hash, limiter=_password_limiter,  # 为调用传入 limiter。
        )  # 结束 to_thread.run_sync 的参数列表。
        if not matches:  # 仅当条件成立时执行：未满足matches。
            logger.warning("用户登录失败：凭证无效或账号已禁用", username=username)  # 记录需要排查的情况。
            raise InvalidCredentialsError()  # 抛出创建 InvalidCredentialsError 实例，交由上层处理。

        token = create_access_token(user_id=user.id, username=user.username)  # 组装 access_token，结果存入token。
        logger.info("用户登录成功", user_id=user.id, username=user.username)  # 记录关键运行进展。
        return LoginResponse(  # 返回创建 LoginResponse 实例。
            access_token=token,  # 为调用传入 access_token。
            user=UserInfo.model_validate(user),  # 为调用传入 user。
        )  # 结束 LoginResponse 的参数列表。
