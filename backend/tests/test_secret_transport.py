"""验证敏感凭据混合传输加密（RSA-OAEP-SHA256 + AES-256-GCM）端到端加解密与异常公钥拒绝。"""

from __future__ import annotations

from base64 import b64decode, b64encode

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
import pytest

from app.core.crypto import TRANSPORT_SECRET_PREFIX, seal_secret_for_client
from app.core.exceptions import ApplicationError


def _generate_rsa_pair():
    private_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    spki_der = private_key.public_key().public_bytes(
        encoding=serialization.Encoding.DER,
        format=serialization.PublicFormat.SubjectPublicKeyInfo,
    )
    return private_key, b64encode(spki_der).decode("ascii")


def _client_decrypt(envelope: str, private_key: rsa.RSAPrivateKey) -> str:
    assert envelope.startswith(TRANSPORT_SECRET_PREFIX)
    parts = envelope[len(TRANSPORT_SECRET_PREFIX):].split(".")
    assert len(parts) == 3
    wrapped_key, nonce, ciphertext = (b64decode(p) for p in parts)
    aes_key = private_key.decrypt(
        wrapped_key,
        padding.OAEP(
            mgf=padding.MGF1(algorithm=hashes.SHA256()),
            algorithm=hashes.SHA256(),
            label=None,
        ),
    )
    return AESGCM(aes_key).decrypt(nonce, ciphertext, None).decode("utf-8")


@pytest.mark.parametrize(
    "secret",
    [
        "sk-1234567890abcdef",
        "P@ssw0rd!中文测试",
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9." + "a" * 600,
    ],
)
def test_seal_secret_for_client_roundtrip_arbitrary_length(secret: str):
    private_key, pubkey_b64 = _generate_rsa_pair()
    sealed = seal_secret_for_client(secret, pubkey_b64)
    assert sealed is not None
    assert sealed.startswith(TRANSPORT_SECRET_PREFIX)
    assert secret not in sealed
    assert _client_decrypt(sealed, private_key) == secret


def test_seal_secret_for_client_handles_none_and_rejects_invalid_pubkey():
    _, pubkey_b64 = _generate_rsa_pair()
    assert seal_secret_for_client(None, pubkey_b64) is None
    assert seal_secret_for_client("sk-raw", None) is None
    assert seal_secret_for_client("sk-raw", "   ") is None

    with pytest.raises(ApplicationError) as exc_info:
        seal_secret_for_client("sk-secret", "not-valid-base64!!!")
    assert exc_info.value.code == "INVALID_CLIENT_PUBKEY"
    assert exc_info.value.status_code == 400
