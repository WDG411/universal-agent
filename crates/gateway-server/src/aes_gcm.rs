//! Pure-Rust, zero-dependency AES-256-GCM (NIST SP 800-38D) + OpenSSL RSA-OAEP-SHA256
//! hybrid envelope helper for SEC-02 WebCrypto (`secretTransport.ts`) interoperability.

use std::io::Write;
use std::process::{Command, Stdio};

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const RCON: [u8; 8] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];

fn xtime(x: u8) -> u8 {
    (x << 1) ^ (if (x & 0x80) != 0 { 0x1b } else { 0x00 })
}

fn aes256_expand_key(key: &[u8; 32]) -> [[u8; 16]; 15] {
    let mut w = [[0u8; 4]; 60];
    for i in 0..8 {
        w[i] = [key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]];
    }
    for i in 8..60 {
        let mut t = w[i - 1];
        if i % 8 == 0 {
            t = [
                SBOX[t[1] as usize] ^ RCON[i / 8 - 1],
                SBOX[t[2] as usize],
                SBOX[t[3] as usize],
                SBOX[t[0] as usize],
            ];
        } else if i % 8 == 4 {
            t = [
                SBOX[t[0] as usize],
                SBOX[t[1] as usize],
                SBOX[t[2] as usize],
                SBOX[t[3] as usize],
            ];
        }
        w[i] = [
            w[i - 8][0] ^ t[0],
            w[i - 8][1] ^ t[1],
            w[i - 8][2] ^ t[2],
            w[i - 8][3] ^ t[3],
        ];
    }
    let mut rks = [[0u8; 16]; 15];
    for r in 0..15 {
        for c in 0..4 {
            rks[r][4 * c..4 * c + 4].copy_from_slice(&w[4 * r + c]);
        }
    }
    rks
}

fn aes256_encrypt_block(rks: &[[u8; 16]; 15], input: &[u8; 16]) -> [u8; 16] {
    let mut s = *input;
    for i in 0..16 {
        s[i] ^= rks[0][i];
    }
    for round in 1..15 {
        // SubBytes
        for b in &mut s {
            *b = SBOX[*b as usize];
        }
        // ShiftRows (column-major state)
        let t1 = s[1];
        s[1] = s[5];
        s[5] = s[9];
        s[9] = s[13];
        s[13] = t1;

        let (t2a, t2b) = (s[2], s[6]);
        s[2] = s[10];
        s[6] = s[14];
        s[10] = t2a;
        s[14] = t2b;

        let t3 = s[15];
        s[15] = s[11];
        s[11] = s[7];
        s[7] = s[3];
        s[3] = t3;

        // MixColumns (skip on final round 14)
        if round < 14 {
            for c in 0..4 {
                let i = 4 * c;
                let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
                let t = a0 ^ a1 ^ a2 ^ a3;
                s[i] ^= t ^ xtime(a0 ^ a1);
                s[i + 1] ^= t ^ xtime(a1 ^ a2);
                s[i + 2] ^= t ^ xtime(a2 ^ a3);
                s[i + 3] ^= t ^ xtime(a3 ^ a0);
            }
        }
        // AddRoundKey
        for i in 0..16 {
            s[i] ^= rks[round][i];
        }
    }
    s
}

fn ghash_mul(x: u128, y: u128) -> u128 {
    let mut z: u128 = 0;
    let mut v: u128 = y;
    for i in 0..128 {
        if ((x >> (127 - i)) & 1) != 0 {
            z ^= v;
        }
        let lsb = v & 1;
        v >>= 1;
        if lsb != 0 {
            v ^= 0xe100_0000_0000_0000_0000_0000_0000_0000u128;
        }
    }
    z
}

fn ghash(h: u128, ciphertext: &[u8]) -> [u8; 16] {
    let mut y: u128 = 0;
    for chunk in ciphertext.chunks(16) {
        let mut block = [0u8; 16];
        block[..chunk.len()].copy_from_slice(chunk);
        y = ghash_mul(y ^ u128::from_be_bytes(block), h);
    }
    let mut len_block = [0u8; 16];
    let ct_bits = (ciphertext.len() as u64).wrapping_mul(8);
    len_block[8..16].copy_from_slice(&ct_bits.to_be_bytes());
    y = ghash_mul(y ^ u128::from_be_bytes(len_block), h);
    y.to_be_bytes()
}

/// Encrypt `plaintext` with AES-256-GCM (empty AAD) using 32-byte `key` and 12-byte `iv`.
/// Returns `ciphertext || tag16` (exact WebCrypto `AES-GCM` output layout).
pub fn aes256_gcm_encrypt(key: &[u8; 32], iv: &[u8; 12], plaintext: &[u8]) -> Vec<u8> {
    let rks = aes256_expand_key(key);
    let h_bytes = aes256_encrypt_block(&rks, &[0u8; 16]);
    let h = u128::from_be_bytes(h_bytes);

    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(iv);
    j0[15] = 1;

    let mut out = Vec::with_capacity(plaintext.len() + 16);
    let mut ctr: u32 = 2;
    for chunk in plaintext.chunks(16) {
        let mut cb = j0;
        cb[12..16].copy_from_slice(&ctr.to_be_bytes());
        let ks = aes256_encrypt_block(&rks, &cb);
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ ks[i]);
        }
        ctr = ctr.wrapping_add(1);
    }

    let s = ghash(h, &out);
    let ej0 = aes256_encrypt_block(&rks, &j0);
    for i in 0..16 {
        out.push(s[i] ^ ej0[i]);
    }
    out
}

/// Wrap `cek` using RSA-OAEP-SHA256 against an SPKI DER public key via `openssl pkeyutl`.
/// Returns `Ok(wrapped_bytes)` on valid RSA public keys, or `Err` for non-RSA / synthetic test keys.
pub fn rsa_oaep_sha256_wrap(spki_der: &[u8], cek: &[u8; 32]) -> Result<Vec<u8>, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let pub_path = std::env::temp_dir().join(format!("agent_sec02_pub_{}_{}.der", pid, seq));
    std::fs::write(&pub_path, spki_der).map_err(|e| e.to_string())?;

    let mut child = Command::new("openssl")
        .arg("pkeyutl")
        .arg("-encrypt")
        .arg("-pubin")
        .arg("-keyform")
        .arg("DER")
        .arg("-inkey")
        .arg(&pub_path)
        .arg("-pkeyopt")
        .arg("rsa_padding_mode:oaep")
        .arg("-pkeyopt")
        .arg("rsa_oaep_md:sha256")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = std::fs::remove_file(&pub_path);
            e.to_string()
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cek);
    }
    let output = child.wait_with_output().map_err(|e| {
        let _ = std::fs::remove_file(&pub_path);
        e.to_string()
    })?;
    let _ = std::fs::remove_file(&pub_path);

    if output.status.success() && !output.stdout.is_empty() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::hex_encode;

    #[test]
    fn nist_aes256_gcm_vector_matches() {
        // NIST SP 800-38D Test Case 14: key = 0^256, iv = 0^96, pt = 0^128, aad = ""
        let key = [0u8; 32];
        let iv = [0u8; 12];
        let pt = [0u8; 16];
        let out = aes256_gcm_encrypt(&key, &iv, &pt);
        assert_eq!(out.len(), 32);
        assert_eq!(
            hex_encode(&out[..16]),
            "cea7403d4d606b6e074ec5d3baf39d18"
        );
        assert_eq!(
            hex_encode(&out[16..]),
            "d0d1c8a799996bf0265b98b5d48ab919"
        );
    }
}
