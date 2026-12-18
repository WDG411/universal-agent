use super::*;

#[test]
fn parses_postgres_urls_and_decodes_bytea() {
    let cfg =
        PgConnConfig::from_url("postgresql+psycopg://agent:p%40ss@127.0.0.1:5432/agent_react")
            .unwrap();
    assert_eq!(cfg.user, "agent");
    assert_eq!(cfg.password, "p@ss");
    assert_eq!(cfg.host, "127.0.0.1");
    assert_eq!(cfg.port, 5432);
    assert_eq!(cfg.database, "agent_react");

    assert_eq!(pg_decode_bytea("\\x68656c6c6f"), Some(b"hello".to_vec()));
}

#[test]
fn client_debug_omits_password_and_exposes_pool_status() {
    let client =
        PgClient::from_url("postgres://agent:super_secret_pw@127.0.0.1:5432/agent_react")
            .unwrap();
    let dbg = format!("{:?}", client);
    assert!(dbg.contains("agent_react"));
    assert!(!dbg.contains("super_secret_pw"));
    let (connections, idle) = client.pool_status();
    assert_eq!(connections, 0);
    assert_eq!(idle, 0);
}

#[test]
fn decodes_extended_query_binary_types_into_pg_row_strings() {
    assert_eq!(decode_pg_binary_value(&Type::BOOL, &[1]).unwrap(), "t");
    assert_eq!(decode_pg_binary_value(&Type::BOOL, &[0]).unwrap(), "f");
    assert_eq!(
        decode_pg_binary_value(&Type::INT2, &42_i16.to_be_bytes()).unwrap(),
        "42"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::INT4, &(-12345_i32).to_be_bytes()).unwrap(),
        "-12345"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::INT8, &9_876_543_210_i64.to_be_bytes()).unwrap(),
        "9876543210"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::FLOAT4, &1.5_f32.to_be_bytes()).unwrap(),
        "1.5"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::FLOAT8, &3.25_f64.to_be_bytes()).unwrap(),
        "3.25"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::TEXT, b"hello world").unwrap(),
        "hello world"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::VARCHAR, b"varchar-val").unwrap(),
        "varchar-val"
    );

    let uuid_bytes: [u8; 16] = [
        0x55, 0x0e, 0x84, 0x00, 0xe2, 0x9b, 0x41, 0xd4, 0xa7, 0x16, 0x44, 0x66, 0x55, 0x44,
        0x00, 0x00,
    ];
    assert_eq!(
        decode_pg_binary_value(&Type::UUID, &uuid_bytes).unwrap(),
        "550e8400-e29b-41d4-a716-446655440000"
    );
    assert!(decode_pg_binary_value(&Type::UUID, &[1, 2, 3]).is_err());

    // JSON and JSONB (with 0x01 version prefix)
    assert_eq!(
        decode_pg_binary_value(&Type::JSON, br#"{"a":1}"#).unwrap(),
        r#"{"a":1}"#
    );
    let mut jsonb_raw = vec![0x01];
    jsonb_raw.extend_from_slice(br#"{"k":"v"}"#);
    assert_eq!(
        decode_pg_binary_value(&Type::JSONB, &jsonb_raw).unwrap(),
        r#"{"k":"v"}"#
    );

    // BYTEA matches SimpleQuery `\x...` format and round-trips through pg_decode_bytea
    let bytea_str = decode_pg_binary_value(&Type::BYTEA, b"\xde\xad\xbe\xef").unwrap();
    assert_eq!(bytea_str, "\\xdeadbeef");
    assert_eq!(pg_decode_bytea(&bytea_str), Some(vec![0xde, 0xad, 0xbe, 0xef]));

    // TIMESTAMPTZ / TIMESTAMP / DATE (PG epoch 2000-01-01T00:00:00Z)
    assert_eq!(
        decode_pg_binary_value(&Type::TIMESTAMPTZ, &0_i64.to_be_bytes()).unwrap(),
        "2000-01-01T00:00:00Z"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::TIMESTAMP, &1_500_000_i64.to_be_bytes()).unwrap(),
        "2000-01-01T00:00:01.500000"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::DATE, &0_i32.to_be_bytes()).unwrap(),
        "2000-01-01"
    );

    // PgTextCell accepts arbitrary PostgreSQL types and parses via FromSql
    assert!(PgTextCell::accepts(&Type::JSONB));
    assert!(PgTextCell::accepts(&Type::UUID));
    let cell = PgTextCell::from_sql(&Type::INT4, &77_i32.to_be_bytes()).unwrap();
    assert_eq!(cell.0, "77");
}

#[test]
fn normalize_text_casts_skips_string_literals_and_arrays() {
    assert_eq!(
        PgClient::normalize_text_casts("SELECT $1::uuid, $2::jsonb, $3::timestamptz").as_ref(),
        "SELECT $1::text::uuid, $2::text::jsonb, $3::text::timestamptz"
    );
    assert_eq!(
        PgClient::normalize_text_casts("SELECT '$1::uuid', 'it''s $2::jsonb', $3::uuid").as_ref(),
        "SELECT '$1::uuid', 'it''s $2::jsonb', $3::text::uuid"
    );
    assert_eq!(
        PgClient::normalize_text_casts("SELECT $1::text[]::uuid[]").as_ref(),
        "SELECT $1::text[]::uuid[]"
    );
}

#[test]
fn escape_pg_like_escapes_backslash_percent_and_underscore() {
    assert_eq!(escape_pg_like("100%_a\\b"), r"100\%\_a\\b");
    assert_eq!(escape_pg_like("plain text"), "plain text");
}

#[test]
fn pg_row_accessors_cover_present_missing_and_malformed_cells() {
    let row = PgRow {
        columns: vec![
            "flag_t".to_string(),
            "flag_true".to_string(),
            "flag_one".to_string(),
            "flag_f".to_string(),
            "i64_ok".to_string(),
            "u64_ok".to_string(),
            "f64_ok".to_string(),
            "bad_num".to_string(),
            "null_col".to_string(),
        ],
        values: vec![
            Some("t".to_string()),
            Some("true".to_string()),
            Some("1".to_string()),
            Some("f".to_string()),
            Some("-42".to_string()),
            Some("99".to_string()),
            Some("3.5".to_string()),
            Some("not_a_number".to_string()),
            None,
        ],
    };

    assert_eq!(row.get("flag_t"), Some("t"));
    assert_eq!(row.get("null_col"), None);
    assert_eq!(row.get("nonexistent"), None);
    assert_eq!(row.get_str("null_col"), "");
    assert!(row.get_bool("flag_t"));
    assert!(row.get_bool("flag_true"));
    assert!(row.get_bool("flag_one"));
    assert!(!row.get_bool("flag_f"));
    assert!(!row.get_bool("nonexistent"));
    assert_eq!(row.get_i64("i64_ok"), Some(-42));
    assert_eq!(row.get_i64("bad_num"), None);
    assert_eq!(row.get_u64("u64_ok"), Some(99));
    assert_eq!(row.get_u64("i64_ok"), None);
    assert_eq!(row.get_f64("f64_ok"), Some(3.5));
    assert_eq!(row.get_f64("bad_num"), None);
}

#[test]
fn pg_decode_bytea_rejects_missing_prefix_odd_len_and_bad_hex() {
    assert_eq!(pg_decode_bytea("\\x"), Some(Vec::new()));
    assert_eq!(pg_decode_bytea("\\x0aFF"), Some(vec![0x0a, 0xff]));
    assert_eq!(pg_decode_bytea("68656c6c6f"), None);
    assert_eq!(pg_decode_bytea("\\x123"), None);
    assert_eq!(pg_decode_bytea("\\xzz"), None);
}

#[test]
fn decode_pg_binary_value_handles_edge_lengths_and_fallbacks() {
    assert!(decode_pg_binary_value(&Type::TIMESTAMPTZ, &[0, 1, 2]).is_err());
    assert!(decode_pg_binary_value(&Type::TIMESTAMP, &[0, 1, 2]).is_err());
    assert!(decode_pg_binary_value(&Type::DATE, &[0, 1]).is_err());
    // JSONB without leading 0x01 version byte still decodes UTF-8 safely
    assert_eq!(
        decode_pg_binary_value(&Type::JSONB, br#"{"raw":true}"#).unwrap(),
        r#"{"raw":true}"#
    );
    // Unknown custom wire type: valid UTF-8 returns text, non-UTF-8 returns hex escape
    assert_eq!(
        decode_pg_binary_value(&Type::XML, b"<ok/>").unwrap(),
        "<ok/>"
    );
    assert_eq!(
        decode_pg_binary_value(&Type::XML, &[0xff, 0xfe]).unwrap(),
        "\\xfffe"
    );
}
