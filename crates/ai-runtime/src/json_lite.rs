//! Lightweight JSON serializer and parser facade for `ai-runtime` production adapters.
//!
//! Backed by `serde_json` for RFC 8259 parsing and string escaping while preserving
//! allocation-free `std::fmt::Write` numeric/vector serialization on hot paths
//! (e.g., 1024-dim Milvus dense/sparse vectors) with NaN/Inf guards.

use std::fmt::Write as _;

use crate::rag::SparseVector;

pub fn push_json_string_or_u32(out: &mut String, val: u32) {
    let _ = write!(out, "{}", val);
}

pub fn push_json_f32(out: &mut String, val: f32) {
    if val.is_finite() {
        let _ = write!(out, "{}", val);
    } else {
        out.push('0');
    }
}

pub fn push_f32_array(out: &mut String, values: &[f32]) {
    out.push('[');
    for (i, &v) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_json_f32(out, v);
    }
    out.push(']');
}

pub fn push_sparse_object(out: &mut String, sparse: &SparseVector) {
    out.push('{');
    for (i, (k, &w)) in sparse.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\":", k);
        push_json_f32(out, w);
    }
    out.push('}');
}

pub fn push_json_string(out: &mut String, s: &str) {
    if let Ok(encoded) = serde_json::to_string(s) {
        out.push_str(&encoded);
    } else {
        out.push_str("\"\"");
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

pub fn obj_get<'a>(entries: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    for (k, v) in entries {
        if k == key {
            return Some(v);
        }
    }
    None
}

pub fn obj_get_str<'a>(entries: &'a [(String, JsonValue)], key: &str) -> Option<&'a str> {
    obj_get(entries, key).and_then(JsonValue::as_str)
}

pub fn obj_get_bool(entries: &[(String, JsonValue)], key: &str) -> Option<bool> {
    obj_get(entries, key).and_then(JsonValue::as_bool)
}

pub fn obj_get_u64(entries: &[(String, JsonValue)], key: &str) -> Option<u64> {
    match obj_get(entries, key) {
        Some(JsonValue::Number(n)) => n.parse::<u64>().ok(),
        _ => None,
    }
}

pub fn obj_get_i64(entries: &[(String, JsonValue)], key: &str) -> Option<i64> {
    match obj_get(entries, key) {
        Some(JsonValue::Number(n)) => n.parse::<i64>().ok(),
        _ => None,
    }
}

pub fn obj_get_f32(entries: &[(String, JsonValue)], key: &str) -> Option<f32> {
    match obj_get(entries, key) {
        Some(JsonValue::Number(n)) => n.parse::<f32>().ok(),
        _ => None,
    }
}

pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let value: serde_json::Value = serde_json::from_str(input).map_err(|err| err.to_string())?;
    Ok(from_serde_value(value))
}

fn from_serde_value(value: serde_json::Value) -> JsonValue {
    match value {
        serde_json::Value::Null => JsonValue::Null,
        serde_json::Value::Bool(b) => JsonValue::Bool(b),
        serde_json::Value::Number(n) => JsonValue::Number(n.to_string()),
        serde_json::Value::String(s) => JsonValue::String(s),
        serde_json::Value::Array(items) => {
            JsonValue::Array(items.into_iter().map(from_serde_value).collect())
        }
        serde_json::Value::Object(map) => JsonValue::Object(
            map.into_iter()
                .map(|(k, v)| (k, from_serde_value(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_booleans_utf8_and_surrogate_pairs() {
        let parsed = parse_json(r#"{"ok":true,"fail":false,"msg":"你好\n世界\uD83D\uDE00"}"#)
            .expect("parse json");
        let obj = parsed.as_object().expect("object");
        assert_eq!(obj_get_bool(obj, "ok"), Some(true));
        assert_eq!(obj_get_bool(obj, "fail"), Some(false));
        assert_eq!(obj_get_str(obj, "msg"), Some("你好\n世界😀"));
    }

    #[test]
    fn serializes_dense_and_sparse_vectors_without_nan() {
        let mut out = String::new();
        push_f32_array(
            &mut out,
            &[0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.25],
        );
        assert_eq!(out, "[0.5,0,0,0,-1.25]");

        let mut sparse = SparseVector::new();
        sparse.insert(7, 1.5);
        sparse.insert(42, 0.25);
        let mut s_out = String::new();
        push_sparse_object(&mut s_out, &sparse);
        assert_eq!(s_out, r#"{"7":1.5,"42":0.25}"#);
    }

    #[test]
    fn escapes_strings_and_rejects_invalid_json() {
        let mut out = String::new();
        push_json_string(&mut out, "a\"b\\c\n\u{0001}你好");
        assert_eq!(out, r#""a\"b\\c\n\u0001你好""#);
        assert!(parse_json("{\"a\":1} trailing").is_err());
        assert!(parse_json("").is_err());
    }
}
