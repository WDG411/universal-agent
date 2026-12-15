//! Pure-Rust cryptographic primitives: SHA-256, HMAC-SHA256, Hex, Base64URL/Std, and HS256 JWT.

use crate::json::{json_string, parse_json};

use super::{constant_time_eq, CryptoError};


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
