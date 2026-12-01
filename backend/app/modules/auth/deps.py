# 请求依赖验证 Bearer Token、解码用户 ID 并检查当前账号。流式入口的鉴权会释放短事务。

from fastapi import Depends
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import UnauthorizedError
from app.core.logging import get_logger
from app.core.security import decode_access_token
from app.infra.database import get_session

from .models import User
from .repository import AuthRepository

logger = get_logger(__name__)

_bearer_scheme = HTTPBearer(auto_error=False)


# 适合普通 HTTP 路由，返回已核验的用户实体。
async def get_current_user(
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),
    session: AsyncSession = Depends(get_session),
) -> User:
    """FastAPI 公共鉴权依赖：校验 JWT 并返回当前活跃 User 实体"""
    if credentials is None or credentials.scheme.lower() != "bearer":
        raise UnauthorizedError("缺少认证令牌")

    payload = decode_access_token(credentials.credentials)
    try:
        user_id = int(payload["sub"])
    except (TypeError, ValueError) as exc:
        raise UnauthorizedError("令牌用户标识格式错误", code="INVALID_TOKEN") from exc

    user = await AuthRepository(session).get_by_id(user_id)
    if user is None or user.status != "active":
        logger.warning("鉴权被拒：用户不存在或已禁用", user_id=user_id)
        raise UnauthorizedError("用户不存在或已禁用")
    return user


# 开流前读取并校验账号，只保留用户 ID，不将 SQLAlchemy 会话带入 SSE 生命周期。
async def get_stream_user_id(
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),
    session: AsyncSession = Depends(get_session, scope="function"),
) -> int:
    """长连接鉴权完成后及时归还数据库连接。"""
    user = await get_current_user(credentials, session)
    return user.id
