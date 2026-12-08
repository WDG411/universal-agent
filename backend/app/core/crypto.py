# 跨模块共享的凭据加解密原语（存库 Fernet 对称加密 + 响应传输 RSA-OAEP/AES-256-GCM 混合封装）。

from __future__ import annotations

from base64 import b64decode, b64encode, urlsafe_b64encode
from hashlib import sha256
import os

from cryptography.fernet import Fernet, InvalidToken, MultiFernet
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

from app.core.config import settings
from app.core.exceptions import ApplicationError

CLIENT_PUBKEY_HEADER = "X-Client-Pubkey"
TRANSPORT_SECRET_PREFIX = "enc:v1:"


def _derive_fernet(secret: str) -> Fernet:
    key = sha256(b"agent-react:model-api-key:v1\0" + secret.encode("utf-8")).digest()
    return Fernet(urlsafe_b64encode(key))


def _secret_candidates() -> list[str]:
    """返回主密钥及可选的历史遗留密文密钥（用于平滑解密存量密文，新写入统一使用应用主密钥）。"""
    primary = settings.app_secret
    legacy = (settings.model_credentials.secret or "").strip()
    candidates: list[str] = []
    if primary:
        candidates.append(primary)
    if legacy and legacy not in candidates:
        candidates.append(legacy)
    if not candidates:
        raise ApplicationError(
            "服务端未配置统一密钥 APP_SECRET_KEY，无法加解密敏感凭据",
            status_code=500,
            code="APP_SECRET_UNCONFIGURED",
        )
    return candidates


def _cipher() -> MultiFernet:
    return MultiFernet([_derive_fernet(secret) for secret in _secret_candidates()])


def encrypt_key(value: str) -> bytes:
    """使用统一应用密钥加密敏感凭据文本。"""
    return _cipher().encrypt(value.encode("utf-8"))


def decrypt_key(value: bytes) -> str:
    """解密敏感凭据密文（优先使用统一主密钥，并兼容解密历史独立密钥密文）。"""
    try:
        return _cipher().decrypt(value).decode("utf-8")
    except InvalidToken as exc:
        raise ApplicationError(
            "无法读取已加密凭据，请检查服务端 APP_SECRET_KEY 配置",
            code="MODEL_KEY_DECRYPTION_FAILED",
        ) from exc


def _load_client_rsa_pubkey(pubkey_b64: str) -> rsa.RSAPublicKey:
    try:
        der = b64decode(pubkey_b64.strip(), validate=True)
        pub = serialization.load_der_public_key(der)
    except Exception as exc:  # noqa: BLE001
        raise ApplicationError(
            "无效的客户端传输公钥格式",
            status_code=400,
            code="INVALID_CLIENT_PUBKEY",
        ) from exc
    if not isinstance(pub, rsa.RSAPublicKey) or pub.key_size < 2048:
        raise ApplicationError(
            "客户端传输公钥必须是不少于 2048 位的 RSA 公钥",
            status_code=400,
            code="INVALID_CLIENT_PUBKEY",
        )
    return pub


def seal_secret_for_client(plaintext: str | None, client_pubkey_b64: str | None) -> str | None:
    """使用客户端会话临时 RSA-OAEP 公钥 + 随机 AES-256-GCM 密钥封装敏感文本，避免响应体明文传输。

    信封格式：`enc:v1:<b64(rsa_oaep_wrapped_aes_key)>.<b64(gcm_nonce_12B)>.<b64(aes_gcm_ciphertext_with_tag)>`
    """
    if plaintext is None:
        return None
    if not client_pubkey_b64 or not client_pubkey_b64.strip():
        return plaintext

    pub = _load_client_rsa_pubkey(client_pubkey_b64)
    aes_key = os.urandom(32)
    nonce = os.urandom(12)
    ciphertext = AESGCM(aes_key).encrypt(nonce, plaintext.encode("utf-8"), None)
    wrapped_key = pub.encrypt(
        aes_key,
        padding.OAEP(
            mgf=padding.MGF1(algorithm=hashes.SHA256()),
            algorithm=hashes.SHA256(),
            label=None,
        ),
    )
    return (
        f"{TRANSPORT_SECRET_PREFIX}"
        f"{b64encode(wrapped_key).decode('ascii')}."
        f"{b64encode(nonce).decode('ascii')}."
        f"{b64encode(ciphertext).decode('ascii')}"
    )
