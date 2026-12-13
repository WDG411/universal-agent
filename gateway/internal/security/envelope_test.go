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
	"strings"
	"testing"
)

func TestSEC01PasswordRoundTrip(t *testing.T) {
	master := "0123456789abcdef0123456789abcdef"
	enc, err := EncryptPasswordSEC01(master, "v1", "MyAdminPass#2026")
	if err != nil {
		t.Fatalf("encrypt failed: %v", err)
	}
	if !strings.HasPrefix(enc, "pwd:v1:") {
		t.Fatalf("unexpected prefix: %s", enc)
	}
	plain, err := DecryptPasswordSEC01(master, enc)
	if err != nil {
		t.Fatalf("decrypt failed: %v", err)
	}
	if plain != "MyAdminPass#2026" {
		t.Fatalf("expected original password, got %q", plain)
	}
}

func TestSEC02FailClosedBehavior(t *testing.T) {
	// Missing header -> nil (never plaintext)
	res, err := SealTransportSecretSEC02("", "sk-secret-value")
	if err != nil || res != nil {
		t.Fatalf("expected (nil, nil) on missing pubkey, got (%v, %v)", res, err)
	}

	// Malformed header -> ErrInvalidClientPubkey
	if _, err := SealTransportSecretSEC02("not-base64!!!", "sk-secret"); !errors.Is(err, ErrInvalidClientPubkey) {
		t.Fatalf("expected ErrInvalidClientPubkey for malformed header, got %v", err)
	}

	// Weak 1024-bit RSA key -> ErrInvalidClientPubkey
	weakKey, err := rsa.GenerateKey(rand.Reader, 1024)
	if err != nil {
		t.Fatalf("generate weak key: %v", err)
	}
	weakDer, _ := x509.MarshalPKIXPublicKey(&weakKey.PublicKey)
	if _, err := SealTransportSecretSEC02(base64.StdEncoding.EncodeToString(weakDer), "sk-secret"); !errors.Is(err, ErrInvalidClientPubkey) {
		t.Fatalf("expected ErrInvalidClientPubkey for 1024-bit key, got %v", err)
	}

	// Valid 2048-bit RSA key -> encrypt and verify client-side decryption
	priv, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatalf("generate 2048-bit key: %v", err)
	}
	spki, err := x509.MarshalPKIXPublicKey(&priv.PublicKey)
	if err != nil {
		t.Fatalf("marshal spki: %v", err)
	}
	sealed, err := SealTransportSecretSEC02(base64.StdEncoding.EncodeToString(spki), "sk-secret-value")
	if err != nil || sealed == nil {
		t.Fatalf("seal failed: %v", err)
	}
	if !strings.HasPrefix(*sealed, "enc:v1:") {
		t.Fatalf("expected enc:v1: prefix, got %s", *sealed)
	}
	rawJSON, err := base64.StdEncoding.DecodeString(strings.TrimPrefix(*sealed, "enc:v1:"))
	if err != nil {
		t.Fatalf("decode envelope json: %v", err)
	}
	var env hybridPayload
	if err := json.Unmarshal(rawJSON, &env); err != nil {
		t.Fatalf("unmarshal envelope: %v", err)
	}
	ek, _ := base64.StdEncoding.DecodeString(env.EK)
	iv, _ := base64.StdEncoding.DecodeString(env.IV)
	ct, _ := base64.StdEncoding.DecodeString(env.CT)
	dek, err := rsa.DecryptOAEP(sha256.New(), rand.Reader, priv, ek, nil)
	if err != nil {
		t.Fatalf("decrypt dek: %v", err)
	}
	block, _ := aes.NewCipher(dek)
	gcm, _ := cipher.NewGCM(block)
	plain, err := gcm.Open(nil, iv, ct, nil)
	if err != nil || string(plain) != "sk-secret-value" {
		t.Fatalf("decrypt payload mismatch: %q err=%v", string(plain), err)
	}
}
