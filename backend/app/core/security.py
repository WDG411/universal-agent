# 统一维护密码哈希、密码校验和 JWT。认证服务在工作线程运行耗资源的哈希操作。

from datetime import datetime, timedelta, timezone
from typing import Any

import jwt
from pwdlib import PasswordHash

from app.core.config import settings
from app.core.exceptions import UnauthorizedError

_password_hasher = PasswordHash.recommended()


# 将用户密码转成可持久化的 Argon2 哈希。
def hash_password(plain_password: str) -> str:
    """将明文密码做不可逆 Argon2 加盐哈希"""
    return _password_hasher.hash(plain_password)


# 使用现有哈希检查凭证，不要求业务层了解算法细节。
def verify_password(plain_password: str, password_hash: str) -> bool:
    """使用常量时间比对校验密码哈希"""
    return _password_hasher.verify(plain_password, password_hash)


# 写入用户标识与有效期并签名，客户端只携带签发的访问令牌。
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


# 校验签名与过期时间后允许鉴权依赖读取用户标识。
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
