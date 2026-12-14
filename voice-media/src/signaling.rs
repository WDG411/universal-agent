//! LiveKit DataChannel signaling models and pure-std JSON codec.
//!
//! Strictly aligned with `contracts/proto/agent/v2/voice_signaling.proto`:
//! `session_ready`, `vad_state`, `transcript_partial`, `transcript_final`,
//! `soft_pause`, `hard_cancel`, `resume_playback`, `assistant_token`,
//! `turn_done`, `error`.

use std::fmt;

/// Top-level LiveKit DataChannel signaling envelope (`agent.v2.VoiceSignalingEvent`).
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceSignalingEvent {
    pub seq: u64,
    pub timestamp_ms: i64,
    pub payload: SignalingPayload,
}

/// Oneof payload variants matching `contracts/proto/agent/v2/voice_signaling.proto`.
#[derive(Debug, Clone, PartialEq)]
pub enum SignalingPayload {
    SessionReady {
        session_id: String,
        output_sample_rate: u32,
    },
    TurnStart {
        turn_id: String,
    },
    VadState {
        speaking: bool,
        amplitude: f32,
        turn_complete_prob: f32,
    },
    TranscriptPartial {
        turn_id: String,
        text: String,
    },
    TranscriptFinal {
        turn_id: String,
        text: String,
    },
    SoftPause {
        turn_id: String,
        fade_out_ms: u32,
    },
    HardCancel {
        turn_id: String,
        reason: String,
    },
    ResumePlayback {
        turn_id: String,
    },
    AssistantToken {
        turn_id: String,
        text: String,
    },
    TurnDone {
        turn_id: String,
        ttfa_ms: u32,
        e2e_ms: u32,
    },
    Error {
        code: String,
        message: String,
    },
}

/// Errors produced when decoding a signaling JSON payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalingError {
    Syntax(String),
    MissingField(&'static str),
    InvalidType {
        field: &'static str,
        expected: &'static str,
    },
    UnknownPayload,
}

impl fmt::Display for SignalingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignalingError::Syntax(msg) => write!(f, "JSON syntax error: {}", msg),
            SignalingError::MissingField(name) => write!(f, "missing required field: {}", name),
            SignalingError::InvalidType { field, expected } => {
                write!(f, "invalid type for field '{}': expected {}", field, expected)
            }
            SignalingError::UnknownPayload => write!(f, "missing or unknown signaling payload"),
        }
    }
}

impl std::error::Error for SignalingError {}

impl VoiceSignalingEvent {
    pub fn new(seq: u64, timestamp_ms: i64, payload: SignalingPayload) -> Self {
        Self {
            seq,
            timestamp_ms,
            payload,
        }
    }

    /// Serializes the signaling event into canonical proto3-compatible JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(160);
        out.push_str("{\"seq\":");
        out.push_str(&self.seq.to_string());
        out.push_str(",\"timestamp_ms\":");
        out.push_str(&self.timestamp_ms.to_string());
        out.push(',');

        match &self.payload {
            SignalingPayload::SessionReady {
                session_id,
                output_sample_rate,
            } => {
                out.push_str("\"session_ready\":{\"session_id\":");
                push_json_string(&mut out, session_id);
                out.push_str(",\"output_sample_rate\":");
                out.push_str(&output_sample_rate.to_string());
                out.push('}');
            }
            SignalingPayload::TurnStart { turn_id } => {
                out.push_str("\"turn_start\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push('}');
            }
            SignalingPayload::VadState {
                speaking,
                amplitude,
                turn_complete_prob,
            } => {
                out.push_str("\"vad_state\":{\"speaking\":");
                out.push_str(if *speaking { "true" } else { "false" });
                out.push_str(",\"amplitude\":");
                push_json_f32(&mut out, *amplitude);
                out.push_str(",\"turn_complete_prob\":");
                push_json_f32(&mut out, *turn_complete_prob);
                out.push('}');
            }
            SignalingPayload::TranscriptPartial { turn_id, text } => {
                out.push_str("\"transcript_partial\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push_str(",\"text\":");
                push_json_string(&mut out, text);
                out.push('}');
            }
            SignalingPayload::TranscriptFinal { turn_id, text } => {
                out.push_str("\"transcript_final\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push_str(",\"text\":");
                push_json_string(&mut out, text);
                out.push('}');
            }
            SignalingPayload::SoftPause {
                turn_id,
                fade_out_ms,
            } => {
                out.push_str("\"soft_pause\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push_str(",\"fade_out_ms\":");
                out.push_str(&fade_out_ms.to_string());
                out.push('}');
            }
            SignalingPayload::HardCancel { turn_id, reason } => {
                out.push_str("\"hard_cancel\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push_str(",\"reason\":");
                push_json_string(&mut out, reason);
                out.push('}');
            }
            SignalingPayload::ResumePlayback { turn_id } => {
                out.push_str("\"resume_playback\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push('}');
            }
            SignalingPayload::AssistantToken { turn_id, text } => {
                out.push_str("\"assistant_token\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push_str(",\"text\":");
                push_json_string(&mut out, text);
                out.push('}');
            }
            SignalingPayload::TurnDone {
                turn_id,
                ttfa_ms,
                e2e_ms,
            } => {
                out.push_str("\"turn_done\":{\"turn_id\":");
                push_json_string(&mut out, turn_id);
                out.push_str(",\"ttfa_ms\":");
                out.push_str(&ttfa_ms.to_string());
                out.push_str(",\"e2e_ms\":");
                out.push_str(&e2e_ms.to_string());
                out.push('}');
            }
            SignalingPayload::Error { code, message } => {
                out.push_str("\"error\":{\"code\":");
                push_json_string(&mut out, code);
                out.push_str(",\"message\":");
                push_json_string(&mut out, message);
                out.push('}');
            }
        }

        out.push('}');
        out
    }

    /// Deserializes a `VoiceSignalingEvent` from JSON.
    pub fn from_json(input: &str) -> Result<Self, SignalingError> {
        let mut parser = JsonParser::new(input);
        let root = parser.parse_value()?;
        parser.skip_ws();
        if !parser.is_eof() {
            return Err(SignalingError::Syntax(
                "unexpected trailing characters".to_string(),
            ));
        }

        let obj = root
            .as_object()
            .ok_or_else(|| SignalingError::Syntax("root must be a JSON object".to_string()))?;

        let seq = req_u64(obj, "seq")?;
        let timestamp_ms = req_i64(obj, "timestamp_ms")?;

        let payload = if let Some(v) = find_field(obj, "session_ready") {
            let sub = expect_obj(v, "session_ready")?;
            SignalingPayload::SessionReady {
                session_id: req_string(sub, "session_id")?,
                output_sample_rate: req_u32(sub, "output_sample_rate")?,
            }
        } else if let Some(v) = find_field(obj, "turn_start") {
            let sub = expect_obj(v, "turn_start")?;
            SignalingPayload::TurnStart {
                turn_id: req_string(sub, "turn_id")?,
            }
        } else if let Some(v) = find_field(obj, "vad_state") {
            let sub = expect_obj(v, "vad_state")?;
            SignalingPayload::VadState {
                speaking: req_bool(sub, "speaking")?,
                amplitude: req_f32(sub, "amplitude")?,
                turn_complete_prob: req_f32(sub, "turn_complete_prob")?,
            }
        } else if let Some(v) = find_field(obj, "transcript_partial") {
            let sub = expect_obj(v, "transcript_partial")?;
            SignalingPayload::TranscriptPartial {
                turn_id: req_string(sub, "turn_id")?,
                text: req_string(sub, "text")?,
            }
        } else if let Some(v) = find_field(obj, "transcript_final") {
            let sub = expect_obj(v, "transcript_final")?;
            SignalingPayload::TranscriptFinal {
                turn_id: req_string(sub, "turn_id")?,
                text: req_string(sub, "text")?,
            }
        } else if let Some(v) = find_field(obj, "soft_pause") {
            let sub = expect_obj(v, "soft_pause")?;
            SignalingPayload::SoftPause {
                turn_id: req_string(sub, "turn_id")?,
                fade_out_ms: req_u32(sub, "fade_out_ms")?,
            }
        } else if let Some(v) = find_field(obj, "hard_cancel") {
            let sub = expect_obj(v, "hard_cancel")?;
            SignalingPayload::HardCancel {
                turn_id: req_string(sub, "turn_id")?,
                reason: req_string(sub, "reason")?,
            }
        } else if let Some(v) = find_field(obj, "resume_playback") {
            let sub = expect_obj(v, "resume_playback")?;
            SignalingPayload::ResumePlayback {
                turn_id: req_string(sub, "turn_id")?,
            }
        } else if let Some(v) = find_field(obj, "assistant_token") {
            let sub = expect_obj(v, "assistant_token")?;
            SignalingPayload::AssistantToken {
                turn_id: req_string(sub, "turn_id")?,
                text: req_string(sub, "text")?,
            }
        } else if let Some(v) = find_field(obj, "turn_done") {
            let sub = expect_obj(v, "turn_done")?;
            SignalingPayload::TurnDone {
                turn_id: req_string(sub, "turn_id")?,
                ttfa_ms: req_u32(sub, "ttfa_ms")?,
                e2e_ms: req_u32(sub, "e2e_ms")?,
            }
        } else if let Some(v) = find_field(obj, "error") {
            let sub = expect_obj(v, "error")?;
            SignalingPayload::Error {
                code: req_string(sub, "code")?,
                message: req_string(sub, "message")?,
            }
        } else {
            return Err(SignalingError::UnknownPayload);
        };

        Ok(Self {
            seq,
            timestamp_ms,
            payload,
        })
    }
}

fn push_json_f32(out: &mut String, val: f32) {
    if val.is_finite() {
        out.push_str(&val.to_string());
    } else {
        out.push('0');
    }
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

// --- Minimal zero-dependency RFC 8259 JSON parser ---

#[derive(Debug, Clone)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array,
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(entries) => Some(entries),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, SignalingError> {
        self.skip_ws();
        let b = self
            .peek()
            .ok_or_else(|| SignalingError::Syntax("unexpected end of JSON".to_string()))?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => {
                self.expect_literal(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            b'n' => {
                self.expect_literal(b"null")?;
                Ok(JsonValue::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            other => Err(SignalingError::Syntax(format!(
                "unexpected byte '{}' at offset {}",
                other as char, self.pos
            ))),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), SignalingError> {
        if self.bytes.len() - self.pos >= lit.len()
            && &self.bytes[self.pos..self.pos + lit.len()] == lit
        {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(SignalingError::Syntax(format!(
                "expected literal at offset {}",
                self.pos
            )))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, SignalingError> {
        self.next_byte(); // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.next_byte();
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(SignalingError::Syntax(format!(
                    "expected object key at offset {}",
                    self.pos
                )));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.next_byte() != Some(b':') {
                return Err(SignalingError::Syntax(format!(
                    "expected ':' after key '{}' at offset {}",
                    key, self.pos
                )));
            }
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => {
                    return Err(SignalingError::Syntax(format!(
                        "expected ',' or '}}' at offset {}",
                        self.pos
                    )))
                }
            }
        }
        Ok(JsonValue::Object(entries))
    }

    fn parse_array(&mut self) -> Result<JsonValue, SignalingError> {
        self.next_byte(); // '['
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.next_byte();
            return Ok(JsonValue::Array);
        }
        loop {
            let _val = self.parse_value()?;
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => {
                    return Err(SignalingError::Syntax(format!(
                        "expected ',' or ']' at offset {}",
                        self.pos
                    )))
                }
            }
        }
        Ok(JsonValue::Array)
    }

    fn parse_string(&mut self) -> Result<String, SignalingError> {
        if self.next_byte() != Some(b'"') {
            return Err(SignalingError::Syntax("expected '\"'".to_string()));
        }
        let mut out = String::new();
        while !self.is_eof() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self
                    .next_byte()
                    .ok_or_else(|| SignalingError::Syntax("unterminated escape".to_string()))?;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'u' => {
                        let code_unit = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code_unit) {
                            // High surrogate: must be followed by \uXXXX low surrogate
                            if self.next_byte() != Some(b'\\') || self.next_byte() != Some(b'u') {
                                return Err(SignalingError::Syntax(
                                    "missing low surrogate".to_string(),
                                ));
                            }
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(SignalingError::Syntax(
                                    "invalid low surrogate".to_string(),
                                ));
                            }
                            let combined = 0x10000
                                + (((code_unit as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(combined).ok_or_else(|| {
                                SignalingError::Syntax("invalid unicode scalar".to_string())
                            })?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code_unit as u32).ok_or_else(|| {
                                SignalingError::Syntax("invalid unicode escape".to_string())
                            })?;
                            out.push(ch);
                        }
                    }
                    _ => {
                        return Err(SignalingError::Syntax(format!(
                            "invalid escape sequence '\\{}'",
                            esc as char
                        )))
                    }
                }
            } else if b < 0x20 {
                return Err(SignalingError::Syntax(
                    "unescaped control character in string".to_string(),
                ));
            } else {
                // Copy full UTF-8 char
                let rest = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|_| {
                    SignalingError::Syntax("invalid UTF-8 in JSON string".to_string())
                })?;
                let ch = rest
                    .chars()
                    .next()
                    .ok_or_else(|| SignalingError::Syntax("unexpected EOF".to_string()))?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(SignalingError::Syntax("unterminated string".to_string()))
    }

    fn parse_hex4(&mut self) -> Result<u16, SignalingError> {
        if self.bytes.len() - self.pos < 4 {
            return Err(SignalingError::Syntax("truncated \\u escape".to_string()));
        }
        let slice = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|_| SignalingError::Syntax("invalid hex escape".to_string()))?;
        self.pos += 4;
        u16::from_str_radix(slice, 16)
            .map_err(|_| SignalingError::Syntax(format!("invalid hex escape: {}", slice)))
    }

    fn parse_number(&mut self) -> Result<String, SignalingError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while let Some(b'0'..=b'9') = self.peek() {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(SignalingError::Syntax(format!(
                    "invalid number at offset {}",
                    start
                )))
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err(SignalingError::Syntax(
                    "expected digits after decimal point".to_string(),
                ));
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err(SignalingError::Syntax(
                    "expected digits in exponent".to_string(),
                ));
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| SignalingError::Syntax("invalid number UTF-8".to_string()))?;
        Ok(s.to_string())
    }
}

fn find_field<'a>(entries: &'a [(String, JsonValue)], name: &str) -> Option<&'a JsonValue> {
    for (k, v) in entries {
        if k == name {
            return Some(v);
        }
    }
    None
}

fn expect_obj<'a>(
    v: &'a JsonValue,
    field: &'static str,
) -> Result<&'a [(String, JsonValue)], SignalingError> {
    v.as_object().ok_or(SignalingError::InvalidType {
        field,
        expected: "object",
    })
}

fn req_string(entries: &[(String, JsonValue)], field: &'static str) -> Result<String, SignalingError> {
    match find_field(entries, field) {
        Some(JsonValue::String(s)) => Ok(s.clone()),
        Some(_) => Err(SignalingError::InvalidType {
            field,
            expected: "string",
        }),
        None => Err(SignalingError::MissingField(field)),
    }
}

fn req_bool(entries: &[(String, JsonValue)], field: &'static str) -> Result<bool, SignalingError> {
    match find_field(entries, field) {
        Some(JsonValue::Bool(b)) => Ok(*b),
        Some(_) => Err(SignalingError::InvalidType {
            field,
            expected: "bool",
        }),
        None => Err(SignalingError::MissingField(field)),
    }
}

fn req_u64(entries: &[(String, JsonValue)], field: &'static str) -> Result<u64, SignalingError> {
    match find_field(entries, field) {
        Some(JsonValue::Number(n)) => n.parse::<u64>().map_err(|_| SignalingError::InvalidType {
            field,
            expected: "u64",
        }),
        Some(_) => Err(SignalingError::InvalidType {
            field,
            expected: "u64",
        }),
        None => Err(SignalingError::MissingField(field)),
    }
}

fn req_i64(entries: &[(String, JsonValue)], field: &'static str) -> Result<i64, SignalingError> {
    match find_field(entries, field) {
        Some(JsonValue::Number(n)) => n.parse::<i64>().map_err(|_| SignalingError::InvalidType {
            field,
            expected: "i64",
        }),
        Some(_) => Err(SignalingError::InvalidType {
            field,
            expected: "i64",
        }),
        None => Err(SignalingError::MissingField(field)),
    }
}

fn req_u32(entries: &[(String, JsonValue)], field: &'static str) -> Result<u32, SignalingError> {
    match find_field(entries, field) {
        Some(JsonValue::Number(n)) => n.parse::<u32>().map_err(|_| SignalingError::InvalidType {
            field,
            expected: "u32",
        }),
        Some(_) => Err(SignalingError::InvalidType {
            field,
            expected: "u32",
        }),
        None => Err(SignalingError::MissingField(field)),
    }
}

fn req_f32(entries: &[(String, JsonValue)], field: &'static str) -> Result<f32, SignalingError> {
    match find_field(entries, field) {
        Some(JsonValue::Number(n)) => n.parse::<f32>().map_err(|_| SignalingError::InvalidType {
            field,
            expected: "f32",
        }),
        Some(_) => Err(SignalingError::InvalidType {
            field,
            expected: "f32",
        }),
        None => Err(SignalingError::MissingField(field)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_ten_voice_signaling_events() {
        let events = vec![
            VoiceSignalingEvent::new(
                1,
                1_700_000_000_001,
                SignalingPayload::SessionReady {
                    session_id: "sess-01".to_string(),
                    output_sample_rate: 24_000,
                },
            ),
            VoiceSignalingEvent::new(
                2,
                1_700_000_000_020,
                SignalingPayload::VadState {
                    speaking: true,
                    amplitude: 0.42,
                    turn_complete_prob: 0.15,
                },
            ),
            VoiceSignalingEvent::new(
                3,
                1_700_000_000_120,
                SignalingPayload::TranscriptPartial {
                    turn_id: "t-1".to_string(),
                    text: "你好，\"世界\"\n测试".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                4,
                1_700_000_000_300,
                SignalingPayload::TranscriptFinal {
                    turn_id: "t-1".to_string(),
                    text: "今天天气怎么样？".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                5,
                1_700_000_000_500,
                SignalingPayload::SoftPause {
                    turn_id: "t-1".to_string(),
                    fade_out_ms: 30,
                },
            ),
            VoiceSignalingEvent::new(
                6,
                1_700_000_000_560,
                SignalingPayload::ResumePlayback {
                    turn_id: "t-1".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                7,
                1_700_000_000_700,
                SignalingPayload::HardCancel {
                    turn_id: "t-1".to_string(),
                    reason: "sustained_user_speech".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                8,
                1_700_000_000_800,
                SignalingPayload::AssistantToken {
                    turn_id: "t-2".to_string(),
                    text: "今天晴朗微风。".to_string(),
                },
            ),
            VoiceSignalingEvent::new(
                9,
                1_700_000_001_100,
                SignalingPayload::TurnDone {
                    turn_id: "t-2".to_string(),
                    ttfa_ms: 280,
                    e2e_ms: 850,
                },
            ),
            VoiceSignalingEvent::new(
                10,
                1_700_000_001_200,
                SignalingPayload::Error {
                    code: "TTS_STREAM_ERROR".to_string(),
                    message: "CosyVoice2 backend unavailable".to_string(),
                },
            ),
        ];

        for ev in events {
            let json = ev.to_json();
            let decoded = VoiceSignalingEvent::from_json(&json)
                .unwrap_or_else(|e| panic!("failed to decode {}: {}", json, e));
            assert_eq!(decoded, ev);
        }
    }

    #[test]
    fn decode_handles_unicode_escapes_and_rejects_malformed_json() {
        let raw = r#"{"seq": 42, "timestamp_ms": 999, "assistant_token": {"turn_id": "t-9", "text": "\u4f60\u597d\uD83D\uDE00"}}"#;
        let ev = VoiceSignalingEvent::from_json(raw).expect("valid unicode escapes");
        assert_eq!(
            ev.payload,
            SignalingPayload::AssistantToken {
                turn_id: "t-9".to_string(),
                text: "你好😀".to_string(),
            }
        );

        assert!(matches!(
            VoiceSignalingEvent::from_json(r#"{"seq":1,"timestamp_ms":2}"#),
            Err(SignalingError::UnknownPayload)
        ));
        assert!(matches!(
            VoiceSignalingEvent::from_json(r#"{"seq":"bad","timestamp_ms":2,"resume_playback":{"turn_id":"t1"}}"#),
            Err(SignalingError::InvalidType { field: "seq", .. })
        ));
    }
}
