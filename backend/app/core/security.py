from datetime import datetime, timedelta, timezone
from typing import Any

import jwt
from pwdlib import PasswordHash

from app.core.config import settings
from app.core.exceptions import UnauthorizedError

_password_hasher = PasswordHash.recommended()


def hash_password(plain_password: str) -> str:
    """将明文密码做不可逆 Argon2 加盐哈希"""
    return _password_hasher.hash(plain_password)


def verify_password(plain_password: str, password_hash: str) -> bool:
    """使用常量时间比对校验密码哈希"""
    return _password_hasher.verify(plain_password, password_hash)


def create_access_token(user_id: int, username: str) -> str:
    """为已认证用户签发 JWT Access Token"""
    now = datetime.now(timezone.utc)
    expire = now + timedelta(minutes=settings.jwt.expire_minutes)
    payload: dict[str, Any] = {
        "sub": str(user_id),
        "username": username,
        "iat": int(now.timestamp()),
        "exp": int(expire.timestamp()),
    }
    return jwt.encode(
        payload,
        settings.jwt.secret_key,
        algorithm=settings.jwt.algorithm,
    )


def decode_access_token(token: str) -> dict[str, Any]:
    """解析并校验 JWT Token，失败时统一抛出 401 UnauthorizedError"""
    try:
        payload = jwt.decode(
            token,
            settings.jwt.secret_key,
            algorithms=[settings.jwt.algorithm],
        )
    except jwt.ExpiredSignatureError as exc:
        raise UnauthorizedError("登录已过期，请重新登录", code="TOKEN_EXPIRED") from exc
    except jwt.InvalidTokenError as exc:
        raise UnauthorizedError("无效的访问令牌", code="INVALID_TOKEN") from exc

    if not payload.get("sub"):
        raise UnauthorizedError("访问令牌缺少用户标识", code="INVALID_TOKEN")
    return payload
