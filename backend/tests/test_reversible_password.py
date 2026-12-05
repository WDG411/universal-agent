"""Unit tests for reversible AES-256-GCM password encryption and legacy hash compatibility."""

from __future__ import annotations

from pwdlib import PasswordHash

from app.core.security import (
    decrypt_password,
    hash_password,
    is_reversible_password,
    verify_password,
)


def test_reversible_password_round_trip_and_verification() -> None:
    plain = "S3cur3!Pass#2026"
    stored_a = hash_password(plain)
    stored_b = hash_password(plain)

    assert is_reversible_password(stored_a)
    assert stored_a.startswith("aesgcm$")
    assert stored_a != stored_b  # random 96-bit nonce per encryption
    assert decrypt_password(stored_a) == plain
    assert decrypt_password(stored_b) == plain
    assert verify_password(plain, stored_a) is True
    assert verify_password("wrong-password", stored_a) is False


def test_max_length_password_fits_varchar_255() -> None:
    plain = "a" * 128
    stored = hash_password(plain)
    assert len(stored) <= 255
    assert decrypt_password(stored) == plain
    assert verify_password(plain, stored) is True


def test_tampered_ciphertext_fails_decrypt_and_verify() -> None:
    stored = hash_password("hello-world-123")
    tampered = stored[:-2] + ("AA" if not stored.endswith("AA") else "BB")
    assert decrypt_password(tampered) is None
    assert verify_password("hello-world-123", tampered) is False


def test_legacy_argon2_hash_still_verifies_and_returns_none_on_decrypt() -> None:
    legacy_hash = PasswordHash.recommended().hash("legacy-secret-99")
    assert is_reversible_password(legacy_hash) is False
    assert decrypt_password(legacy_hash) is None
    assert verify_password("legacy-secret-99", legacy_hash) is True
    assert verify_password("bad-guess", legacy_hash) is False
