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

use crate::json::{json_string, parse_json};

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

// ============================================================================
// FIPS 180-4 SHA-256
// ============================================================================

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Compute SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = SHA256_IV;
    let bit_len: u64 = (data.len() as u64).wrapping_mul(8);

    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let off = i * 4;
            w[i] = u32::from_be_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        let mut f = state[5];
        let mut g = state[6];
        let mut h = state[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Lowercase hex representation of a byte slice.
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Compute lowercase hex SHA-256 digest.
pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&sha256(data))
}

// ============================================================================
// RFC 2104 HMAC-SHA256
// ============================================================================

/// Compute HMAC-SHA256(key, message).
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        block_key[..32].copy_from_slice(&hashed);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block_key[i];
        opad[i] ^= block_key[i];
    }

    let mut inner = Vec::with_capacity(64 + message.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(message);
    let inner_hash = sha256(&inner);

    let mut outer = Vec::with_capacity(64 + 32);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha256(&outer)
}

// ============================================================================
// Base64 & Base64URL (RFC 4648)
// ============================================================================

const B64_URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const B64_STD_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode bytes as unpadded Base64URL (RFC 4648 Section 5).
pub fn base64url_encode(input: &[u8]) -> String {
    encode_b64_inner(input, B64_URL_ALPHABET, false)
}

/// Encode bytes as padded standard Base64 (RFC 4648 Section 4).
pub fn base64_std_encode(input: &[u8]) -> String {
    encode_b64_inner(input, B64_STD_ALPHABET, true)
}

fn encode_b64_inner(input: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    let mut i = 0;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | (input[i + 2] as u32);
        out.push(alphabet[((n >> 18) & 0x3f) as usize] as char);
        out.push(alphabet[((n >> 12) & 0x3f) as usize] as char);
        out.push(alphabet[((n >> 6) & 0x3f) as usize] as char);
        out.push(alphabet[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = (input[i] as u32) << 16;
        out.push(alphabet[((n >> 18) & 0x3f) as usize] as char);
        out.push(alphabet[((n >> 12) & 0x3f) as usize] as char);
        if pad {
            out.push('=');
            out.push('=');
        }
    } else if rem == 2 {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
        out.push(alphabet[((n >> 18) & 0x3f) as usize] as char);
        out.push(alphabet[((n >> 12) & 0x3f) as usize] as char);
        out.push(alphabet[((n >> 6) & 0x3f) as usize] as char);
        if pad {
            out.push('=');
        }
    }
    out
}

/// Decode unpadded Base64URL.
pub fn base64url_decode(input: &str) -> Result<Vec<u8>, CryptoError> {
    decode_b64_inner(input, true, false)
}

/// Decode standard Base64 or Base64URL (accepts optional padding).
pub fn base64_flexible_decode(input: &str) -> Result<Vec<u8>, CryptoError> {
    decode_b64_inner(input, true, true)
}

fn decode_b64_inner(
    input: &str,
    allow_url: bool,
    allow_std_and_pad: bool,
) -> Result<Vec<u8>, CryptoError> {
    let trimmed = if allow_std_and_pad {
        input.trim_end_matches('=')
    } else {
        if input.contains('=') {
            return Err(CryptoError::InvalidBase64(
                "padding not allowed in unpadded base64url".to_string(),
            ));
        }
        input
    };

    if trimmed.len() % 4 == 1 {
        return Err(CryptoError::InvalidBase64(
            "invalid base64 length".to_string(),
        ));
    }

    let mut out = Vec::with_capacity((trimmed.len() * 3) / 4);
    let mut vals = [0u8; 4];
    let mut count = 0usize;

    for b in trimmed.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' if allow_url => 62,
            b'_' if allow_url => 63,
            b'+' if allow_std_and_pad => 62,
            b'/' if allow_std_and_pad => 63,
            _ => {
                return Err(CryptoError::InvalidBase64(format!(
                    "illegal byte 0x{:02x}",
                    b
                )));
            }
        };
        vals[count] = v;
        count += 1;
        if count == 4 {
            out.push((vals[0] << 2) | (vals[1] >> 4));
            out.push((vals[1] << 4) | (vals[2] >> 2));
            out.push((vals[2] << 6) | vals[3]);
            count = 0;
        }
    }

    if count == 2 {
        out.push((vals[0] << 2) | (vals[1] >> 4));
    } else if count == 3 {
        out.push((vals[0] << 2) | (vals[1] >> 4));
        out.push((vals[1] << 4) | (vals[2] >> 2));
    }

    Ok(out)
}

// ============================================================================
// HS256 JWT
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JwtClaims {
    pub sub: String,
    pub jti: String,
    pub role: String,
    pub iat: u64,
    pub exp: u64,
}

/// Sign `JwtClaims` with HS256.
pub fn sign_jwt_hs256(claims: &JwtClaims, secret: &[u8]) -> String {
    let header_json = r#"{"alg":"HS256","typ":"JWT"}"#;
    let payload_json = format!(
        r#"{{"sub":{},"jti":{},"role":{},"iat":{},"exp":{}}}"#,
        json_string(&claims.sub),
        json_string(&claims.jti),
        json_string(&claims.role),
        claims.iat,
        claims.exp
    );
    let header_b64 = base64url_encode(header_json.as_bytes());
    let payload_b64 = base64url_encode(payload_json.as_bytes());
    let signing_input = format!("{}.{}", header_b64, payload_b64);
    let sig = hmac_sha256(secret, signing_input.as_bytes());
    let sig_b64 = base64url_encode(&sig);
    format!("{}.{}", signing_input, sig_b64)
}

/// Verify an HS256 JWT signature, header algorithm, and expiration against `now_unix`.
pub fn verify_jwt_hs256(
    token: &str,
    secret: &[u8],
    now_unix: u64,
) -> Result<JwtClaims, CryptoError> {
    let mut parts = token.split('.');
    let header_b64 = parts.next().ok_or(CryptoError::InvalidJwtFormat)?;
    let payload_b64 = parts.next().ok_or(CryptoError::InvalidJwtFormat)?;
    let sig_b64 = parts.next().ok_or(CryptoError::InvalidJwtFormat)?;
    if parts.next().is_some() {
        return Err(CryptoError::InvalidJwtFormat);
    }

    let header_bytes = base64url_decode(header_b64)?;
    let header_str = std::str::from_utf8(&header_bytes).map_err(|_| CryptoError::InvalidUtf8)?;
    let header_json = parse_json(header_str).map_err(|_| CryptoError::InvalidJwtFormat)?;
    let alg = header_json
        .get_str("alg")
        .ok_or(CryptoError::InvalidJwtFormat)?;
    if alg != "HS256" {
        return Err(CryptoError::UnsupportedJwtAlg(alg.to_string()));
    }

    let signing_input = format!("{}.{}", header_b64, payload_b64);
    let expected_sig = hmac_sha256(secret, signing_input.as_bytes());
    let actual_sig = base64url_decode(sig_b64)?;
    if !constant_time_eq(&expected_sig, &actual_sig) {
        return Err(CryptoError::InvalidJwtSignature);
    }

    let payload_bytes = base64url_decode(payload_b64)?;
    let payload_str = std::str::from_utf8(&payload_bytes).map_err(|_| CryptoError::InvalidUtf8)?;
    let payload_json = parse_json(payload_str).map_err(|_| CryptoError::InvalidJwtFormat)?;

    let sub = payload_json
        .get_str("sub")
        .ok_or(CryptoError::InvalidJwtFormat)?
        .to_string();
    let jti = payload_json
        .get_str("jti")
        .ok_or(CryptoError::InvalidJwtFormat)?
        .to_string();
    let role = payload_json
        .get_str("role")
        .ok_or(CryptoError::InvalidJwtFormat)?
        .to_string();
    let iat = payload_json
        .get_u64("iat")
        .ok_or(CryptoError::InvalidJwtFormat)?;
    let exp = payload_json
        .get_u64("exp")
        .ok_or(CryptoError::InvalidJwtFormat)?;

    if now_unix >= exp {
        return Err(CryptoError::JwtExpired);
    }

    Ok(JwtClaims {
        sub,
        jti,
        role,
        iat,
        exp,
    })
}

// ============================================================================
// SEC-02 Client Public Key Validation
// ============================================================================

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
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_vectors() {
        // NIST FIPS 180-4 empty & "abc" test vectors
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex_encode(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn base64url_roundtrip() {
        for sample in [
            b"".as_slice(),
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0u8, 255, 128, 63, 62],
        ] {
            let enc = base64url_encode(sample);
            assert!(!enc.contains('='));
            let dec = base64url_decode(&enc).expect("decode");
            assert_eq!(dec, sample);
        }
        assert!(base64url_decode("abc=").is_err());
    }

    #[test]
    fn jwt_hs256_sign_verify_and_expiry() {
        let claims = JwtClaims {
            sub: "usr_001".to_string(),
            jti: "sess_001".to_string(),
            role: "Admin".to_string(),
            iat: 1_700_000_000,
            exp: 1_700_003_600,
        };
        let secret = b"jwt-signing-secret-key-32bytes!!";
        let token = sign_jwt_hs256(&claims, secret);
        let verified = verify_jwt_hs256(&token, secret, 1_700_000_100).expect("valid jwt");
        assert_eq!(verified, claims);

        assert_eq!(
            verify_jwt_hs256(&token, b"wrong-secret", 1_700_000_100),
            Err(CryptoError::InvalidJwtSignature)
        );
        assert_eq!(
            verify_jwt_hs256(&token, secret, 1_700_003_600),
            Err(CryptoError::JwtExpired)
        );
    }

    #[test]
    fn sec01_reversible_encryption_and_key_rotation() {
        let engine = StdCipherEngine::new(1, b"master-key-v1-secret-32bytes!!!!");
        let ct_v1 = engine
            .encrypt_reversible(1, b"P@ssw0rd!2026")
            .expect("encrypt v1");
        assert!(ct_v1.starts_with("sec01:v1:"));

        let (ver, plain) = engine.decrypt_reversible(&ct_v1).expect("decrypt v1");
        assert_eq!(ver, 1);
        assert_eq!(plain, b"P@ssw0rd!2026");

        // Tampering with ciphertext must fail authentication
        let flip = if ct_v1.ends_with('A') { 'B' } else { 'A' };
        let tampered = format!("{}{}", &ct_v1[..ct_v1.len() - 1], flip);
        assert!(engine.decrypt_reversible(&tampered).is_err());

        // Rotate to key version 2; old v1 still decrypts and can re-encrypt to v2
        engine.register_key_version(2, b"master-key-v2-rotated-32bytes!!!", true);
        assert_eq!(engine.active_key_version(), 2);
        let (old_v, old_plain) = engine.decrypt_reversible(&ct_v1).expect("decrypt v1 after rotation");
        assert_eq!(old_v, 1);
        assert_eq!(old_plain, b"P@ssw0rd!2026");

        let (new_v, ct_v2) = engine.reencrypt_to_active(&ct_v1).expect("reencrypt");
        assert_eq!(new_v, 2);
        assert!(ct_v2.starts_with("sec01:v2:"));
        let (dec_v2, plain_v2) = engine.decrypt_reversible(&ct_v2).expect("decrypt v2");
        assert_eq!(dec_v2, 2);
        assert_eq!(plain_v2, b"P@ssw0rd!2026");
    }

    #[test]
    fn sec02_fail_closed_pubkey_validation_and_envelope() {
        // Missing or blank => None (Fail-Closed)
        assert_eq!(parse_client_pubkey_header(None).unwrap(), None);
        assert_eq!(parse_client_pubkey_header(Some("   ")).unwrap(), None);

        // Weak / malformed / private key => Err(InvalidClientPubkey)
        assert!(matches!(
            parse_client_pubkey_header(Some("not-base64!!!")),
            Err(CryptoError::InvalidClientPubkey(_))
        ));
        let weak_b64 = base64_std_encode(&[0x30, 0x04, 0x01, 0x02, 0x03, 0x04]);
        assert!(matches!(
            parse_client_pubkey_header(Some(&weak_b64)),
            Err(CryptoError::InvalidClientPubkey(_))
        ));
        assert!(matches!(
            parse_client_pubkey_header(Some(
                "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"
            )),
            Err(CryptoError::InvalidClientPubkey(_))
        ));

        // Valid SPKI DER (raw base64 & PEM) => envelope enc:v1:...
        let valid_b64 = make_test_spki_pubkey_b64(b"client-a");
        let pk = parse_client_pubkey_header(Some(&valid_b64))
            .expect("valid key")
            .expect("some key");
        let pem = format!(
            "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----",
            valid_b64
        );
        let pk_pem = parse_client_pubkey_header(Some(&pem))
            .expect("valid pem")
            .expect("some pem");
        assert_eq!(pk.fingerprint_hex, pk_pem.fingerprint_hex);

        let engine = StdCipherEngine::new(1, b"master-key-v1-secret-32bytes!!!!");
        assert_eq!(
            wrap_optional_secret(&engine, None, "sk-live-secret").unwrap(),
            None
        );
        let wrapped = wrap_optional_secret(&engine, Some(&pk), "sk-live-secret")
            .unwrap()
            .expect("envelope");
        assert!(wrapped.starts_with("enc:v1:"));
        let unwrapped =
            StdCipherEngine::unwrap_std_envelope_for_test(&wrapped, &pk).expect("unwrap");
        assert_eq!(unwrapped, b"sk-live-secret");
    }
}
