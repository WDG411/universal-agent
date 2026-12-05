# 跨模块共享的对称凭据加解密原语（模型平台 API Key、SMTP 发信密码、个人 MinerU Token 共用）。

from base64 import urlsafe_b64encode
from hashlib import sha256

from cryptography.fernet import Fernet, InvalidToken

from app.core.config import settings
from app.core.exceptions import ApplicationError


def _cipher() -> Fernet:
    # 强制使用独立的凭据加密材料，与 JWT_SECRET_KEY 彻底解耦，避免轮换 JWT 密钥导致存库密文无法解密。
    source = settings.model_credentials.secret.strip()
    if not source:
        raise ApplicationError(
            "服务端未配置独立的 MODEL_API_KEY_ENCRYPTION_SECRET，无法加解密敏感凭据",
            status_code=500,
            code="MODEL_KEY_SECRET_UNCONFIGURED",
        )
    key = sha256(b"agent-react:model-api-key:v1\0" + source.encode("utf-8")).digest()
    return Fernet(urlsafe_b64encode(key))


def encrypt_key(value: str) -> bytes:
    """使用应用级独立密钥加密敏感凭据文本。"""
    return _cipher().encrypt(value.encode("utf-8"))


def decrypt_key(value: bytes) -> str:
    """解密敏感凭据密文；密钥不匹配或密文损坏时抛出业务错误。"""
    try:
        return _cipher().decrypt(value).decode("utf-8")
    except InvalidToken as exc:
        raise ApplicationError(
            "无法读取已加密凭据，请检查服务端 MODEL_API_KEY_ENCRYPTION_SECRET 配置",
            code="MODEL_KEY_DECRYPTION_FAILED",
        ) from exc
