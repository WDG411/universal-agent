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

    // Tampering with ciphertext/tag must fail authentication.
    // Flip a full non-padding base64url character (second-to-last char) instead of the final
    // character whose low 2 bits are ignored padding for a 32-byte HMAC tag.
    let mut chars: Vec<char> = ct_v1.chars().collect();
    let idx = chars.len() - 2;
    chars[idx] = if chars[idx] == 'A' { 'Z' } else { 'A' };
    let tampered: String = chars.into_iter().collect();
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
