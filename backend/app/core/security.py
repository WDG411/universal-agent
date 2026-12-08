# 统一维护可逆密码加解密、历史哈希兼容校验和令牌签发（共享统一应用主密钥）。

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


def _derive_password_aesgcm(secret: str) -> AESGCM:
    """基于给定主密钥派生独立 256-bit AES-GCM 密钥，用于可逆密码存储。"""
    key = sha256(b"agent-react:user-password:aesgcm:v1\0" + secret.encode("utf-8")).digest()
    return AESGCM(key)


def _password_secret_candidates() -> list[str]:
    primary = settings.app_secret
    legacy = (settings.model_credentials.secret or "").strip()
    candidates: list[str] = []
    if primary:
        candidates.append(primary)
    if legacy and legacy not in candidates:
        candidates.append(legacy)
    return candidates


def is_reversible_password(stored: str) -> bool:
    """判断存储凭据是否为可逆 AES-256-GCM 密文格式。"""
    return isinstance(stored, str) and stored.startswith(_REVERSIBLE_PREFIX)


def hash_password(plain_password: str) -> str:
    """使用统一应用主密钥派生的 AES-256-GCM 认证加密保存用户密码（密文长度稳定落在 varchar(255) 内）。"""
    nonce = os.urandom(_AESGCM_NONCE_BYTES)
    ciphertext = _derive_password_aesgcm(settings.app_secret).encrypt(nonce, plain_password.encode("utf-8"), None)
    token = urlsafe_b64encode(nonce + ciphertext).decode("ascii")
    return f"{_REVERSIBLE_PREFIX}{token}"


def decrypt_password(stored: str) -> str | None:
    """解密可逆密码密文（优先使用统一主密钥，并兼容解密历史独立密钥密文）。"""
    if not is_reversible_password(stored):
        return None
    payload = stored[len(_REVERSIBLE_PREFIX):]
    try:
        raw = urlsafe_b64decode(payload.encode("ascii"))
    except ValueError:
        return None
    if len(raw) <= _AESGCM_NONCE_BYTES:
        return None
    nonce, ciphertext = raw[:_AESGCM_NONCE_BYTES], raw[_AESGCM_NONCE_BYTES:]
    for secret in _password_secret_candidates():
        try:
            return _derive_password_aesgcm(secret).decrypt(nonce, ciphertext, None).decode("utf-8")
        except (InvalidTag, UnicodeDecodeError):
            continue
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
    """为已认证用户签发访问令牌"""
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
        settings.app_secret,
        algorithm=settings.jwt.algorithm,
    )


# 校验签名与过期时间后允许鉴权依赖读取用户标识。
def decode_access_token(token: str) -> dict[str, Any]:
    """解析并校验访问令牌，失败时统一抛出 401 UnauthorizedError"""
    try:
        payload = jwt.decode(
            token,
            settings.app_secret,
            algorithms=[settings.jwt.algorithm],
            issuer=_TOKEN_ISSUER,
            options={"require": ["exp", "sub", "iss", "jti", "sid"]},
        )
    except jwt.ExpiredSignatureError as exc:
        raise UnauthorizedError("登录已过期，请重新登录") from exc
    except jwt.InvalidTokenError as exc:
        raise UnauthorizedError("无效的认证凭证") from exc
    return payload
