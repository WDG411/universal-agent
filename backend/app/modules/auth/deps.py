# 在短事务中校验 JWT、登录会话、账户及 RBAC 权限，SSE 只持有已验证的身份字段。

from collections.abc import Callable, Coroutine
from typing import Any
from uuid import UUID

from fastapi import Depends
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ForbiddenError, UnauthorizedError
from app.core.security import decode_access_token
from app.infra.analytics import record_user_activity
from app.infra.database import get_session

from .models import User
from .sessions import AccessIdentity, authorized_user

_bearer = HTTPBearer(auto_error=False)


def _decode(credentials: HTTPAuthorizationCredentials | None) -> AccessIdentity:
    if credentials is None or credentials.scheme.lower() != "bearer":
        raise UnauthorizedError("缺少认证令牌")
    payload = decode_access_token(credentials.credentials)
    try:
        return AccessIdentity(int(payload["sub"]), UUID(payload["sid"]))
    except (ValueError, TypeError, KeyError, AttributeError) as exc:
        raise UnauthorizedError("访问令牌标识无效", code="INVALID_TOKEN") from exc


async def _verify(session: AsyncSession, identity: AccessIdentity) -> User:
    user = await authorized_user(session, identity)
    if user is None:
        raise UnauthorizedError("会话已失效，请重新登录", code="SESSION_REVOKED")
    return user


async def get_current_user(
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer),
    session: AsyncSession = Depends(get_session),
) -> User:
    user = await _verify(session, _decode(credentials))
    await record_user_activity(user.id)
    return user


def require_permission(permission_code: str) -> Callable[..., Coroutine[Any, Any, User]]:
    """声明式 RBAC 权限点校验依赖；无权限时统一返回 403 PERMISSION_DENIED。"""
    async def _dependency(user: User = Depends(get_current_user)) -> User:
        if not user.has_permission(permission_code):
            raise ForbiddenError("无权执行该操作", code="PERMISSION_DENIED")
        return user

    return _dependency


def require_role(role_code: str) -> Callable[..., Coroutine[Any, Any, User]]:
    """声明式 RBAC 角色校验依赖；日常管理接口优先使用 require_permission。"""
    async def _dependency(user: User = Depends(get_current_user)) -> User:
        if not user.has_role(role_code):
            raise ForbiddenError("无权访问该资源", code="PERMISSION_DENIED")
        return user

    return _dependency


async def get_stream_identity(
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer),
    session: AsyncSession = Depends(get_session, scope="function"),
) -> AccessIdentity:
    identity = _decode(credentials)
    await _verify(session, identity)
    await record_user_activity(identity.user_id)
    return identity


async def get_stream_user_id(identity: AccessIdentity = Depends(get_stream_identity)) -> int:
    return identity.user_id
