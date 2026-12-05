# 统一维护可逆密码加解密、历史哈希兼容校验和 JWT。

from base64 import urlsafe_b64decode, urlsafe_b64encode
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import hmac
import os
from typing import Any
from uuid import UUID, uuid4

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
import jwt
from pwdlib import PasswordHash

from app.core.config import settings
from app.core.exceptions import UnauthorizedError

_password_hasher = PasswordHash.recommended()

# 隔离新账号库签发的令牌，防止旧令牌绑定到新库中复用的数字账号 ID。
_TOKEN_ISSUER = "agent-react.identity.v2"

_REVERSIBLE_PREFIX = "aesgcm$"
_AESGCM_NONCE_BYTES = 12


def _password_aesgcm() -> AESGCM:
    """基于服务端密钥派生独立 256-bit AES-GCM 密钥，用于可逆密码存储。"""
    source = (settings.model_credentials.secret or "").strip() or settings.jwt.secret_key.strip()
    key = sha256(b"agent-react:user-password:aesgcm:v1\0" + source.encode("utf-8")).digest()
    return AESGCM(key)


def is_reversible_password(stored: str) -> bool:
    """判断存储凭据是否为可逆 AES-256-GCM 密文格式。"""
    return isinstance(stored, str) and stored.startswith(_REVERSIBLE_PREFIX)


def hash_password(plain_password: str) -> str:
    """使用可逆 AES-256-GCM 认证加密保存用户密码（密文长度稳定落在 varchar(255) 内）。"""
    nonce = os.urandom(_AESGCM_NONCE_BYTES)
    ciphertext = _password_aesgcm().encrypt(nonce, plain_password.encode("utf-8"), None)
    token = urlsafe_b64encode(nonce + ciphertext).decode("ascii")
    return f"{_REVERSIBLE_PREFIX}{token}"


def decrypt_password(stored: str) -> str | None:
    """解密可逆密码密文；若为历史不可逆哈希或无法解密则返回 None。"""
    if not is_reversible_password(stored):
        return None
    payload = stored[len(_REVERSIBLE_PREFIX):]
    try:
        raw = urlsafe_b64decode(payload.encode("ascii"))
        if len(raw) <= _AESGCM_NONCE_BYTES:
            return None
        nonce, ciphertext = raw[:_AESGCM_NONCE_BYTES], raw[_AESGCM_NONCE_BYTES:]
        return _password_aesgcm().decrypt(nonce, ciphertext, None).decode("utf-8")
    except (ValueError, InvalidTag, UnicodeDecodeError):
        return None


def verify_password(plain_password: str, password_hash: str) -> bool:
    """校验用户密码：优先解密可逆密文常量时间比对，同时兼容历史 Argon2 不可逆哈希。"""
    if is_reversible_password(password_hash):
        decrypted = decrypt_password(password_hash)
        if decrypted is None:
            return False
        return hmac.compare_digest(decrypted.encode("utf-8"), plain_password.encode("utf-8"))
    try:
        return _password_hasher.verify(plain_password, password_hash)
    except Exception:
        return False


# 写入用户标识与有效期并签名，客户端只携带签发的访问令牌。
def create_access_token(user_id: int, username: str, sid: UUID) -> str:
    """为已认证用户签发 JWT Access Token"""
    now = datetime.now(timezone.utc)
    expire = now + timedelta(minutes=settings.jwt.expire_minutes)
    payload: dict[str, Any] = {
        "iss": _TOKEN_ISSUER,
        "sub": str(user_id),
        "jti": uuid4().hex,
        "sid": str(sid),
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
            options={"require": ["exp", "iat", "sub", "sid"]},
            issuer=_TOKEN_ISSUER,
        )
    except jwt.ExpiredSignatureError as exc:
        raise UnauthorizedError("登录已过期，请重新登录", code="TOKEN_EXPIRED") from exc
    except jwt.InvalidTokenError as exc:
        raise UnauthorizedError("无效的访问令牌", code="INVALID_TOKEN") from exc

    if not payload.get("sub"):
        raise UnauthorizedError("访问令牌缺少用户标识", code="INVALID_TOKEN")
    return payload
