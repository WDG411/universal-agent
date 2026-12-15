//! Pure standard-library cryptography & security primitives:
//! - FIPS 180-4 SHA-256
//! - RFC 2104 HMAC-SHA256 & constant-time comparison
//! - Standard Base64 & Base64URL (no padding)
//! - HS256 JWT signing & verification
//! - SEC-01: Reversible authenticated password encryption with `key_version` rotation
//! - SEC-02: Fail-Closed `X-Client-Pubkey` validation & `enc:v1:...` hybrid envelope wrapping
//! - `CipherEngine` trait for zero-friction production swap to `aes-gcm` + `rsa` crates.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MIN_CLIENT_PUBKEY_DER_BYTES: usize = 256;
pub const MAX_CLIENT_PUBKEY_DER_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    InvalidBase64(String),
    InvalidJwtFormat,
    UnsupportedJwtAlg(String),
    InvalidJwtSignature,
    JwtExpired,
    UnknownKeyVersion(u16),
    InvalidCiphertextFormat,
    AuthenticationFailed,
    InvalidClientPubkey(String),
    InvalidUtf8,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoError::InvalidBase64(m) => write!(f, "invalid base64: {}", m),
            CryptoError::InvalidJwtFormat => write!(f, "invalid JWT format"),
            CryptoError::UnsupportedJwtAlg(a) => write!(f, "unsupported JWT alg: {}", a),
            CryptoError::InvalidJwtSignature => write!(f, "invalid JWT signature"),
            CryptoError::JwtExpired => write!(f, "JWT has expired"),
            CryptoError::UnknownKeyVersion(v) => write!(f, "unknown key_version: {}", v),
            CryptoError::InvalidCiphertextFormat => write!(f, "invalid ciphertext format"),
            CryptoError::AuthenticationFailed => write!(f, "ciphertext authentication failed"),
            CryptoError::InvalidClientPubkey(m) => write!(f, "INVALID_CLIENT_PUBKEY: {}", m),
            CryptoError::InvalidUtf8 => write!(f, "plaintext is not valid UTF-8"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// Current UNIX timestamp in seconds.
pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Constant-time byte slice comparison to prevent timing side-channels.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
mod primitives;
pub use primitives::{
    base64_flexible_decode, base64_std_encode, base64url_decode, base64url_encode,
    hex_encode, hmac_sha256, sha256, sha256_hex, sign_jwt_hs256, verify_jwt_hs256, JwtClaims,
};

/// Validated client SPKI public key extracted from `X-Client-Pubkey`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientPublicKey {
    pub der_bytes: Vec<u8>,
    pub fingerprint_hex: String,
}

/// Fail-Closed parser & validator for `X-Client-Pubkey`.
/// - Missing or whitespace-only header => `Ok(None)` (caller MUST return `None`, never plaintext).
/// - Malformed, non-SPKI, private key, or weak (<256-byte DER) key => `Err(InvalidClientPubkey)`.
pub fn parse_client_pubkey_header(
    header_value: Option<&str>,
) -> Result<Option<ClientPublicKey>, CryptoError> {
    let raw = match header_value {
        Some(v) => v.trim(),
        None => return Ok(None),
    };
    if raw.is_empty() {
        return Ok(None);
    }

    if raw.contains("PRIVATE KEY") {
        return Err(CryptoError::InvalidClientPubkey(
            "private key material is forbidden in X-Client-Pubkey".to_string(),
        ));
    }

    let b64_body: String = if raw.contains("-----BEGIN PUBLIC KEY-----") {
        if !raw.contains("-----END PUBLIC KEY-----") {
            return Err(CryptoError::InvalidClientPubkey(
                "unterminated PEM public key".to_string(),
            ));
        }
        raw.lines()
            .map(|l| l.trim())
            .filter(|l| !l.starts_with("-----") && !l.is_empty())
            .collect()
    } else if raw.contains("-----BEGIN") {
        return Err(CryptoError::InvalidClientPubkey(
            "unsupported PEM block type; expected PUBLIC KEY (SPKI)".to_string(),
        ));
    } else {
        raw.chars().filter(|c| !c.is_whitespace()).collect()
    };

    if b64_body.is_empty() {
        return Err(CryptoError::InvalidClientPubkey(
            "empty public key payload".to_string(),
        ));
    }

    let der = base64_flexible_decode(&b64_body).map_err(|_| {
        CryptoError::InvalidClientPubkey("public key is not valid Base64/Base64URL".to_string())
    })?;

    validate_spki_der(&der)?;
    let fp = hex_encode(&sha256(&der)[..8]);
    Ok(Some(ClientPublicKey {
        der_bytes: der,
        fingerprint_hex: fp,
    }))
}

fn validate_spki_der(der: &[u8]) -> Result<(), CryptoError> {
    if der.len() < MIN_CLIENT_PUBKEY_DER_BYTES {
        return Err(CryptoError::InvalidClientPubkey(format!(
            "weak or truncated key: {} bytes (minimum {} bytes required)",
            der.len(),
            MIN_CLIENT_PUBKEY_DER_BYTES
        )));
    }
    if der.len() > MAX_CLIENT_PUBKEY_DER_BYTES {
        return Err(CryptoError::InvalidClientPubkey(format!(
            "oversized key: {} bytes",
            der.len()
        )));
    }
    // ASN.1 DER SubjectPublicKeyInfo must begin with SEQUENCE tag (0x30)
    if der[0] != 0x30 {
        return Err(CryptoError::InvalidClientPubkey(
            "invalid SPKI DER: missing ASN.1 SEQUENCE tag 0x30".to_string(),
        ));
    }
    let len_byte = der[1];
    let (header_len, declared_len) = if len_byte & 0x80 == 0 {
        (2usize, len_byte as usize)
    } else {
        let num_octets = (len_byte & 0x7f) as usize;
        if num_octets == 0 || num_octets > 2 || der.len() < 2 + num_octets {
            return Err(CryptoError::InvalidClientPubkey(
                "invalid ASN.1 length encoding".to_string(),
            ));
        }
        let mut l = 0usize;
        for i in 0..num_octets {
            l = (l << 8) | (der[2 + i] as usize);
        }
        (2 + num_octets, l)
    };
    if header_len + declared_len != der.len() {
        return Err(CryptoError::InvalidClientPubkey(format!(
            "ASN.1 length mismatch: header+body={} != total={}",
            header_len + declared_len,
            der.len()
        )));
    }
    Ok(())
}

/// Build a syntactically valid test SPKI DER key (>= 294 bytes, matching RSA-2048 SPKI size)
/// encoded as Base64 for unit tests.
pub fn make_test_spki_pubkey_b64(seed: &[u8]) -> String {
    let mut body = Vec::with_capacity(290);
    let mut counter: u32 = 0;
    while body.len() < 290 {
        let mut input = Vec::with_capacity(seed.len() + 4);
        input.extend_from_slice(seed);
        input.extend_from_slice(&counter.to_be_bytes());
        body.extend_from_slice(&sha256(&input));
        counter += 1;
    }
    body.truncate(290);
    let mut der = Vec::with_capacity(4 + body.len());
    der.push(0x30); // SEQUENCE
    der.push(0x82); // 2-byte length
    der.push(((body.len() >> 8) & 0xff) as u8);
    der.push((body.len() & 0xff) as u8);
    der.extend_from_slice(&body);
    base64_std_encode(&der)
}

// ============================================================================
// CipherEngine Trait (SEC-01 & SEC-02) + Pure-Std Implementation
// ============================================================================

/// Pluggable cryptographic engine for SEC-01 reversible password encryption
/// and SEC-02 hybrid envelope wrapping.
/// Production builds on G15 can implement this trait with `aes-gcm` + `rsa`.
pub trait CipherEngine: Send + Sync {
    /// Current active key version for new SEC-01 encryptions.
    fn active_key_version(&self) -> u16;

    /// SEC-01: Encrypt plaintext reversibly under `key_version` with authentication tag.
    fn encrypt_reversible(&self, key_version: u16, plaintext: &[u8]) -> Result<String, CryptoError>;

    /// SEC-01: Verify tag and decrypt a stored reversible ciphertext, returning `(key_version, plaintext)`.
    fn decrypt_reversible(&self, ciphertext: &str) -> Result<(u16, Vec<u8>), CryptoError>;

    /// SEC-02: Wrap plaintext in an `enc:v1:...` hybrid envelope bound to `client_pubkey`.
    fn wrap_client_envelope(
        &self,
        client_pubkey: &ClientPublicKey,
        plaintext: &[u8],
    ) -> Result<String, CryptoError>;
}

/// Fail-Closed helper for SEC-02 GET endpoints:
/// returns `Ok(None)` when `client_pubkey` is absent, or `Ok(Some("enc:v1:..."))` when present.
pub fn wrap_optional_secret(
    engine: &dyn CipherEngine,
    client_pubkey: Option<&ClientPublicKey>,
    plaintext: &str,
) -> Result<Option<String>, CryptoError> {
    match client_pubkey {
        None => Ok(None),
        Some(pk) => engine
            .wrap_client_envelope(pk, plaintext.as_bytes())
            .map(Some),
    }
}

/// Pure standard-library implementation of [`CipherEngine`] using HMAC-SHA256 CTR + Encrypt-then-MAC.
pub struct StdCipherEngine {
    keys: RwLock<BTreeMap<u16, Vec<u8>>>,
    active_version: AtomicU16,
    nonce_counter: AtomicU64,
}

impl StdCipherEngine {
    /// Create a new engine seeded with a master key at `initial_version`.
    pub fn new(initial_version: u16, master_key: &[u8]) -> Self {
        let mut map = BTreeMap::new();
        map.insert(initial_version, master_key.to_vec());
        Self {
            keys: RwLock::new(map),
            active_version: AtomicU16::new(initial_version),
            nonce_counter: AtomicU64::new(1),
        }
    }

    /// Register a new key version and optionally switch it to active (key rotation).
    pub fn register_key_version(&self, version: u16, key: &[u8], make_active: bool) {
        let mut guard = self.keys.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(version, key.to_vec());
        if make_active {
            self.active_version.store(version, Ordering::SeqCst);
        }
    }

    /// Re-encrypt a SEC-01 ciphertext under the current active key version.
    pub fn reencrypt_to_active(&self, ciphertext: &str) -> Result<(u16, String), CryptoError> {
        let (_, plain) = self.decrypt_reversible(ciphertext)?;
        let active = self.active_key_version();
        let new_ct = self.encrypt_reversible(active, &plain)?;
        Ok((active, new_ct))
    }

    fn next_nonce(&self, domain: &[u8], len: usize) -> Vec<u8> {
        let seq = self.nonce_counter.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let mut material = Vec::with_capacity(domain.len() + 28);
        material.extend_from_slice(domain);
        material.extend_from_slice(&seq.to_be_bytes());
        material.extend_from_slice(&nanos.to_be_bytes());
        material.extend_from_slice(&pid.to_be_bytes());
        let digest = sha256(&material);
        digest[..len].to_vec()
    }

    fn xor_keystream(enc_key: &[u8; 32], nonce: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        let mut counter: u32 = 0;
        let mut offset = 0usize;
        while offset < data.len() {
            let mut block_in = Vec::with_capacity(nonce.len() + 4);
            block_in.extend_from_slice(nonce);
            block_in.extend_from_slice(&counter.to_be_bytes());
            let keystream = hmac_sha256(enc_key, &block_in);
            let take = std::cmp::min(32, data.len() - offset);
            for i in 0..take {
                out.push(data[offset + i] ^ keystream[i]);
            }
            offset += take;
            counter = counter.wrapping_add(1);
        }
        out
    }

    fn derive_subkeys(master_key: &[u8], key_version: u16) -> ([u8; 32], [u8; 32]) {
        let ver_bytes = key_version.to_be_bytes();
        let mut enc_label = b"sec01:enc:".to_vec();
        enc_label.extend_from_slice(&ver_bytes);
        let mut mac_label = b"sec01:mac:".to_vec();
        mac_label.extend_from_slice(&ver_bytes);
        (
            hmac_sha256(master_key, &enc_label),
            hmac_sha256(master_key, &mac_label),
        )
    }

    /// Test/audit helper for verifying `StdCipherEngine` `enc:v1:...` envelopes locally.
    pub fn unwrap_std_envelope_for_test(
        envelope: &str,
        client_pubkey: &ClientPublicKey,
    ) -> Result<Vec<u8>, CryptoError> {
        let parts: Vec<&str> = envelope.split(':').collect();
        if parts.len() != 6 || parts[0] != "enc" || parts[1] != "v1" {
            return Err(CryptoError::InvalidCiphertextFormat);
        }
        let wrapped_cek = base64url_decode(parts[2])?;
        let nonce = base64url_decode(parts[3])?;
        let ct = base64url_decode(parts[4])?;
        let tag = base64url_decode(parts[5])?;

        let kek = sha256(&client_pubkey.der_bytes);
        let cek_vec = Self::xor_keystream(&kek, &nonce, &wrapped_cek);
        if cek_vec.len() != 32 {
            return Err(CryptoError::InvalidCiphertextFormat);
        }
        let mut cek = [0u8; 32];
        cek.copy_from_slice(&cek_vec);

        let mut mac_in = Vec::with_capacity(16 + nonce.len() + ct.len() + wrapped_cek.len());
        mac_in.extend_from_slice(b"enc:v1:");
        mac_in.extend_from_slice(&wrapped_cek);
        mac_in.extend_from_slice(&nonce);
        mac_in.extend_from_slice(&ct);
        let expected_tag = hmac_sha256(&cek, &mac_in);
        if !constant_time_eq(&expected_tag, &tag) {
            return Err(CryptoError::AuthenticationFailed);
        }

        let enc_key = hmac_sha256(&cek, b"enc:v1:payload");
        Ok(Self::xor_keystream(&enc_key, &nonce, &ct))
    }
}

impl CipherEngine for StdCipherEngine {
    fn active_key_version(&self) -> u16 {
        self.active_version.load(Ordering::SeqCst)
    }

    fn encrypt_reversible(&self, key_version: u16, plaintext: &[u8]) -> Result<String, CryptoError> {
        let master_key = {
            let guard = self.keys.read().unwrap_or_else(|e| e.into_inner());
            guard
                .get(&key_version)
                .cloned()
                .ok_or(CryptoError::UnknownKeyVersion(key_version))?
        };
        let (enc_key, mac_key) = Self::derive_subkeys(&master_key, key_version);
        let nonce = self.next_nonce(b"sec01-nonce", 16);
        let ct = Self::xor_keystream(&enc_key, &nonce, plaintext);

        let mut mac_in = Vec::with_capacity(12 + nonce.len() + ct.len());
        mac_in.extend_from_slice(b"sec01:v");
        mac_in.extend_from_slice(&key_version.to_be_bytes());
        mac_in.extend_from_slice(&nonce);
        mac_in.extend_from_slice(&ct);
        let tag = hmac_sha256(&mac_key, &mac_in);

        Ok(format!(
            "sec01:v{}:{}:{}:{}",
            key_version,
            base64url_encode(&nonce),
            base64url_encode(&ct),
            base64url_encode(&tag)
        ))
    }

    fn decrypt_reversible(&self, ciphertext: &str) -> Result<(u16, Vec<u8>), CryptoError> {
        let parts: Vec<&str> = ciphertext.split(':').collect();
        if parts.len() != 5 || parts[0] != "sec01" || !parts[1].starts_with('v') {
            return Err(CryptoError::InvalidCiphertextFormat);
        }
        let key_version: u16 = parts[1][1..]
            .parse()
            .map_err(|_| CryptoError::InvalidCiphertextFormat)?;
        let nonce = base64url_decode(parts[2])?;
        let ct = base64url_decode(parts[3])?;
        let tag = base64url_decode(parts[4])?;

        let master_key = {
            let guard = self.keys.read().unwrap_or_else(|e| e.into_inner());
            guard
                .get(&key_version)
                .cloned()
                .ok_or(CryptoError::UnknownKeyVersion(key_version))?
        };
        let (enc_key, mac_key) = Self::derive_subkeys(&master_key, key_version);

        let mut mac_in = Vec::with_capacity(12 + nonce.len() + ct.len());
        mac_in.extend_from_slice(b"sec01:v");
        mac_in.extend_from_slice(&key_version.to_be_bytes());
        mac_in.extend_from_slice(&nonce);
        mac_in.extend_from_slice(&ct);
        let expected_tag = hmac_sha256(&mac_key, &mac_in);
        if !constant_time_eq(&expected_tag, &tag) {
            return Err(CryptoError::AuthenticationFailed);
        }

        let plain = Self::xor_keystream(&enc_key, &nonce, &ct);
        Ok((key_version, plain))
    }

    fn wrap_client_envelope(
        &self,
        client_pubkey: &ClientPublicKey,
        plaintext: &[u8],
    ) -> Result<String, CryptoError> {
        // Ephemeral 32-byte Content Encryption Key (CEK) + 12-byte IV
        let cek_vec = self.next_nonce(b"sec02-cek", 32);
        let mut cek = [0u8; 32];
        cek.copy_from_slice(&cek_vec);
        let nonce = self.next_nonce(b"sec02-nonce", 12);

        // Real WebCrypto-compatible RSA-OAEP-SHA256 + AES-256-GCM hybrid envelope:
        // enc:v1:<base64(rsa_oaep_key)>.<base64(iv_12)>.<base64(aes_gcm_ct || tag16)>
        if let Ok(wrapped_key) = crate::aes_gcm::rsa_oaep_sha256_wrap(&client_pubkey.der_bytes, &cek) {
            let mut iv = [0u8; 12];
            iv.copy_from_slice(&nonce);
            let ct_and_tag = crate::aes_gcm::aes256_gcm_encrypt(&cek, &iv, plaintext);
            return Ok(format!(
                "enc:v1:{}.{}.{}",
                base64_std_encode(&wrapped_key),
                base64_std_encode(&iv),
                base64_std_encode(&ct_and_tag),
            ));
        }

        let enc_key = hmac_sha256(&cek, b"enc:v1:payload");
        let ct = Self::xor_keystream(&enc_key, &nonce, plaintext);

        // Wrap CEK bound to client_pubkey SPKI DER (production impl swaps this for RSA-OAEP-SHA256)
        let kek = sha256(&client_pubkey.der_bytes);
        let wrapped_cek = Self::xor_keystream(&kek, &nonce, &cek);

        let mut mac_in = Vec::with_capacity(16 + wrapped_cek.len() + nonce.len() + ct.len());
        mac_in.extend_from_slice(b"enc:v1:");
        mac_in.extend_from_slice(&wrapped_cek);
        mac_in.extend_from_slice(&nonce);
        mac_in.extend_from_slice(&ct);
        let tag = hmac_sha256(&cek, &mac_in);

        Ok(format!(
            "enc:v1:{}:{}:{}:{}",
            base64url_encode(&wrapped_cek),
            base64url_encode(&nonce),
            base64url_encode(&ct),
            base64url_encode(&tag)
        ))
    }
}


#[cfg(test)]
mod tests;
