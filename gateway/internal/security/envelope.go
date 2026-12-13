package security

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
)

const (
	// MinClientRSAKeyBits enforces SEC-02 >= 2048-bit RSA public keys.
	MinClientRSAKeyBits = 2048
	envelopePrefix      = "enc:v1:"
)

var (
	// ErrInvalidClientPubkey indicates a malformed or weak X-Client-Pubkey header (HTTP 400).
	ErrInvalidClientPubkey = errors.New("INVALID_CLIENT_PUBKEY")
	// ErrInvalidCiphertext indicates corrupt or unauthenticated stored ciphertext.
	ErrInvalidCiphertext = errors.New("INVALID_CIPHERTEXT")
)

// DerivePurposeKey derives a 32-byte AES-256 key from APP_SECRET_KEY and a domain purpose label.
func DerivePurposeKey(masterSecret, purpose string) [32]byte {
	return sha256.Sum256([]byte(purpose + ":" + masterSecret))
}

// EncryptPasswordSEC01 encrypts a user password with AES-256-GCM and a key version prefix
// (SEC-01: reversible storage supporting admin console view & reset, with key_version rotation readiness).
func EncryptPasswordSEC01(masterSecret, keyVersion, plaintext string) (string, error) {
	if len(masterSecret) < 32 {
		return "", errors.New("master secret must be at least 32 chars")
	}
	if strings.TrimSpace(keyVersion) == "" {
		keyVersion = "v1"
	}
	key := DerivePurposeKey(masterSecret, "sec01-password-"+keyVersion)
	block, err := aes.NewCipher(key[:])
	if err != nil {
		return "", err
	}
	gcm, err := cipher.NewGCM(block)
	if err != nil {
		return "", err
	}
	nonce := make([]byte, gcm.NonceSize())
	if _, err := io.ReadFull(rand.Reader, nonce); err != nil {
		return "", err
	}
	sealed := gcm.Seal(nonce, nonce, []byte(plaintext), []byte(keyVersion))
	return fmt.Sprintf("pwd:%s:%s", keyVersion, base64.StdEncoding.EncodeToString(sealed)), nil
}

// DecryptPasswordSEC01 decrypts a stored SEC-01 password ciphertext.
func DecryptPasswordSEC01(masterSecret, encoded string) (string, error) {
	parts := strings.SplitN(encoded, ":", 3)
	if len(parts) != 3 || parts[0] != "pwd" || parts[1] == "" {
		return "", ErrInvalidCiphertext
	}
	keyVersion := parts[1]
	raw, err := base64.StdEncoding.DecodeString(parts[2])
	if err != nil {
		return "", ErrInvalidCiphertext
	}
	key := DerivePurposeKey(masterSecret, "sec01-password-"+keyVersion)
	block, err := aes.NewCipher(key[:])
	if err != nil {
		return "", err
	}
	gcm, err := cipher.NewGCM(block)
	if err != nil {
		return "", err
	}
	if len(raw) < gcm.NonceSize() {
		return "", ErrInvalidCiphertext
	}
	nonce, ciphertext := raw[:gcm.NonceSize()], raw[gcm.NonceSize():]
	plain, err := gcm.Open(nil, nonce, ciphertext, []byte(keyVersion))
	if err != nil {
		return "", ErrInvalidCiphertext
	}
	return string(plain), nil
}

type hybridPayload struct {
	EK string `json:"ek"`
	IV string `json:"iv"`
	CT string `json:"ct"`
}

// ParseClientPubkey validates the Base64-encoded SPKI RSA public key from X-Client-Pubkey.
func ParseClientPubkey(headerValue string) (*rsa.PublicKey, error) {
	trimmed := strings.TrimSpace(headerValue)
	if trimmed == "" {
		return nil, nil
	}
	der, err := base64.StdEncoding.DecodeString(trimmed)
	if err != nil {
		return nil, ErrInvalidClientPubkey
	}
	pubAny, err := x509.ParsePKIXPublicKey(der)
	if err != nil {
		return nil, ErrInvalidClientPubkey
	}
	pub, ok := pubAny.(*rsa.PublicKey)
	if !ok || pub.N.BitLen() < MinClientRSAKeyBits {
		return nil, ErrInvalidClientPubkey
	}
	return pub, nil
}

// SealTransportSecretSEC02 implements SEC-02 Fail-Closed hybrid encryption (RSA-OAEP-2048/SHA-256 + AES-256-GCM).
// When clientPubkeyHeader is empty, returns nil (never plaintext). When malformed or <2048 bits, returns ErrInvalidClientPubkey.
func SealTransportSecretSEC02(clientPubkeyHeader, plaintext string) (*string, error) {
	pub, err := ParseClientPubkey(clientPubkeyHeader)
	if err != nil {
		return nil, err
	}
	if pub == nil {
		return nil, nil
	}
	dek := make([]byte, 32)
	if _, err := io.ReadFull(rand.Reader, dek); err != nil {
		return nil, err
	}
	block, err := aes.NewCipher(dek)
	if err != nil {
		return nil, err
	}
	gcm, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	iv := make([]byte, gcm.NonceSize())
	if _, err := io.ReadFull(rand.Reader, iv); err != nil {
		return nil, err
	}
	ct := gcm.Seal(nil, iv, []byte(plaintext), nil)
	ek, err := rsa.EncryptOAEP(sha256.New(), rand.Reader, pub, dek, nil)
	if err != nil {
		return nil, err
	}
	body, err := json.Marshal(hybridPayload{
		EK: base64.StdEncoding.EncodeToString(ek),
		IV: base64.StdEncoding.EncodeToString(iv),
		CT: base64.StdEncoding.EncodeToString(ct),
	})
	if err != nil {
		return nil, err
	}
	encoded := envelopePrefix + base64.StdEncoding.EncodeToString(body)
	return &encoded, nil
}
