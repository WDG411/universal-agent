# 兼容重导出：共享凭据加解密原语已下沉至 app.core.crypto。

from app.core.crypto import decrypt_key, encrypt_key

__all__ = ["decrypt_key", "encrypt_key"]
