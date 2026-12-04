# 平台密钥在写入时加密，构建共享客户端配置时才解密。数据库与响应不保存明文。

from base64 import urlsafe_b64encode  # 引入 urlsafe_b64encode，供下文使用。
from hashlib import sha256  # 引入 sha256，供下文使用。

from cryptography.fernet import Fernet, InvalidToken  # 引入供本文件共用的 Fernet、InvalidToken。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import ApplicationError  # 引入 ApplicationError，供下文使用。


def _cipher() -> Fernet:
    # 强制使用独立的模型密钥加密材料，与 JWT_SECRET_KEY 彻底解耦，避免轮换 JWT 密钥导致平台 API Key 无法解密。
    source = settings.model_credentials.secret.strip()
    if not source:
        raise ApplicationError(
            "服务端未配置独立的 MODEL_API_KEY_ENCRYPTION_SECRET，无法加解密模型 API Key",
            status_code=500,
            code="MODEL_KEY_SECRET_UNCONFIGURED",
        )
    key = sha256(b"agent-react:model-api-key:v1\0" + source.encode("utf-8")).digest()
    return Fernet(urlsafe_b64encode(key))


def encrypt_key(value: str) -> bytes:
    return _cipher().encrypt(value.encode("utf-8"))


def decrypt_key(value: bytes) -> str:
    try:
        return _cipher().decrypt(value).decode("utf-8")
    except InvalidToken as exc:
        raise ApplicationError(
            "无法读取模型 API Key，请检查服务端 MODEL_API_KEY_ENCRYPTION_SECRET 配置",
            code="MODEL_KEY_DECRYPTION_FAILED",
        ) from exc
