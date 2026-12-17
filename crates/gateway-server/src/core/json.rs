//! Thin `serde_json` facade preserving `gateway-server`'s public JSON value
//! types, accessors, and serialization helpers.

use std::collections::BTreeMap;

/// Escape a string as a JSON string literal (including surrounding quotes).
pub fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// Format an optional string as either a JSON string literal or `null`.
pub fn json_opt_string(opt: Option<&str>) -> String {
    match opt {
        Some(v) => json_string(v),
        None => "null".to_string(),
    }
}

/// Format an optional u64 as either a JSON integer or `null`.
pub fn json_opt_u64(opt: Option<u64>) -> String {
    match opt {
        Some(v) => v.to_string(),
        None => "null".to_string(),
    }
}

/// Lightweight JSON value representation for request parsing and tests.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            JsonValue::Number(n) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|m| m.get(key))
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|v| v.as_str())
    }

    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(|v| v.as_f64())
    }

    pub fn get_i64(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(|v| v.as_i64())
    }

    pub fn get_u64(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(|v| v.as_u64())
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(|v| v.as_bool())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub message: String,
}

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "JSON parse error: {}", self.message)
    }
}

impl std::error::Error for JsonError {}

/// Parse a JSON document into a [`JsonValue`].
pub fn parse_json(input: &str) -> Result<JsonValue, JsonError> {
    let value: serde_json::Value = serde_json::from_str(input).map_err(|e| JsonError {
        message: e.to_string(),
    })?;
    Ok(from_serde_value(value))
}

/// Serialize a [`JsonValue`] to a compact RFC 8259 JSON string.
pub fn serialize_json_value(value: &JsonValue) -> String {
    serde_json::to_string(&to_serde_value(value)).unwrap_or_else(|_| "null".to_string())
}

fn from_serde_value(value: serde_json::Value) -> JsonValue {
    match value {
        serde_json::Value::Null => JsonValue::Null,
        serde_json::Value::Bool(b) => JsonValue::Bool(b),
        serde_json::Value::Number(n) => JsonValue::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => JsonValue::String(s),
        serde_json::Value::Array(arr) => {
            JsonValue::Array(arr.into_iter().map(from_serde_value).collect())
        }
        serde_json::Value::Object(map) => JsonValue::Object(
            map.into_iter()
                .map(|(k, v)| (k, from_serde_value(v)))
                .collect(),
        ),
    }
}

fn to_serde_value(value: &JsonValue) -> serde_json::Value {
    match value {
        JsonValue::Null => serde_json::Value::Null,
        JsonValue::Bool(b) => serde_json::Value::Bool(*b),
        JsonValue::Number(n) => {
            if n.is_finite()
                && n.fract() == 0.0
                && *n >= -9_007_199_254_740_991.0
                && *n <= 9_007_199_254_740_991.0
            {
                return serde_json::Value::Number(serde_json::Number::from(*n as i64));
            }
            serde_json::Number::from_f64(*n)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null)
        }
        JsonValue::String(s) => serde_json::Value::String(s.clone()),
        JsonValue::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(to_serde_value).collect())
        }
        JsonValue::Object(map) => serde_json::Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), to_serde_value(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_parse() {
        let raw = r#"{"status":"ok","count":42,"flag":true,"empty":null,"arr":["a","b\n\"c"]}"#;
        let parsed = parse_json(raw).expect("valid json");
        assert_eq!(parsed.get_str("status"), Some("ok"));
        assert_eq!(parsed.get_u64("count"), Some(42));
        assert_eq!(parsed.get_bool("flag"), Some(true));
        assert_eq!(parsed.get("empty"), Some(&JsonValue::Null));
        let arr = parsed.get("arr").and_then(|v| v.as_array()).unwrap();
        assert_eq!(arr[1].as_str(), Some("b\n\"c"));
        assert_eq!(json_string("b\n\"c"), "\"b\\n\\\"c\"");
        let serialized = serialize_json_value(&parsed);
        assert!(serialized.contains("\"count\":42"), "got {serialized}");
        assert!(!serialized.contains("42.0"), "got {serialized}");
    }
}
