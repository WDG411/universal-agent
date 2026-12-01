# 平台密钥在写入时加密，构建共享客户端配置时才解密。数据库与响应不保存明文。

from base64 import urlsafe_b64encode  # 引入 urlsafe_b64encode，供下文使用。
from hashlib import sha256  # 引入 sha256，供下文使用。

from cryptography.fernet import Fernet, InvalidToken  # 引入供本文件共用的 Fernet、InvalidToken。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import ApplicationError  # 引入 ApplicationError，供下文使用。


def _cipher() -> Fernet:  # 声明 _cipher 入口，具体输入和返回值由签名约束。
    # 使用独立的部署密钥。未设置时，从现有 JWT 密钥按用途分离派生，便于本机开发启动。
    source = settings.model_credentials.secret or settings.jwt.secret_key  # 设置source。
    key = sha256(b"agent-react:model-api-key:v1\0" + source.encode()).digest()  # digest 的结果，结果存入key。
    return Fernet(urlsafe_b64encode(key))  # 返回创建 Fernet 实例。


def encrypt_key(value: str) -> bytes:  # 声明 encrypt_key 入口，具体输入和返回值由签名约束。
    return _cipher().encrypt(value.encode("utf-8"))  # 返回encrypt 的结果。


def decrypt_key(value: bytes) -> str:  # 声明 decrypt_key 入口，具体输入和返回值由签名约束。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        return _cipher().decrypt(value).decode("utf-8")  # 返回decode 的结果。
    except InvalidToken as exc:  # 捕获InvalidToken并进入恢复或响应处理。
        raise ApplicationError("无法读取模型 API Key，请检查服务端加密密钥配置", code="MODEL_KEY_DECRYPTION_FAILED") from exc  # 抛出创建 ApplicationError 实例，交由上层处理。
