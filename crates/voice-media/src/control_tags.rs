//! Streaming interceptor for PSTN LLM control tags (`[DTMF:X]` and `[END_CALL]` / `[END_CALL:<reason>]`).
//!
//! Operates directly on incremental LLM `delta` chunks BEFORE tokens reach
//! `qwen3_tts` (`bistream_tx`), `ClauseSplitter`, `AssistantToken` subtitles, or
//! PostgreSQL message persistence, guaranteeing control tags are never spoken aloud.

/// Extracted PSTN control action embedded in an assistant reply stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PstnControlTag {
    /// Send a single valid DTMF tone (`0-9`, `*`, `#`) to the PSTN line.
    Dtmf(char),
    /// Hang up after the current utterance finishes, with an optional semantic reason
    /// (e.g. `carrier`, `voicemail`, `completed`).
    EndCall { reason: Option<String> },
}

/// Output produced by feeding a single streaming delta into [`ControlTagStreamFilter`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FilteredDelta {
    pub spoken_text: String,
    pub tags: Vec<PstnControlTag>,
}

const MAX_TAG_BUFFER_BYTES: usize = 36;

/// Zero-leakage streaming state machine that strips `[DTMF:0-9*#]`, `[END_CALL]`, and
/// `[END_CALL:<reason>]` across arbitrary token chunk boundaries.
#[derive(Debug, Default)]
pub struct ControlTagStreamFilter {
    pending: String,
    in_bracket: bool,
}

impl ControlTagStreamFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds an incremental text delta and returns safe spoken text plus any recognized tags.
    pub fn push(&mut self, delta: &str) -> FilteredDelta {
        let mut out = FilteredDelta::default();
        for ch in delta.chars() {
            if !self.in_bracket {
                if ch == '[' {
                    self.in_bracket = true;
                    self.pending.clear();
                    self.pending.push('[');
                } else {
                    out.spoken_text.push(ch);
                }
                continue;
            }

            if ch == '[' {
                out.spoken_text.push_str(&self.pending);
                self.pending.clear();
                self.pending.push('[');
                continue;
            }

            self.pending.push(ch);

            if ch == ']' {
                self.in_bracket = false;
                if let Some(tag) = parse_bracket_tag(&self.pending) {
                    out.tags.push(tag);
                } else {
                    out.spoken_text.push_str(&self.pending);
                }
                self.pending.clear();
                continue;
            }

            if self.pending.len() > MAX_TAG_BUFFER_BYTES || !is_possible_tag_prefix(&self.pending) {
                self.in_bracket = false;
                out.spoken_text.push_str(&self.pending);
                self.pending.clear();
            }
        }
        out
    }

    /// Flushes any unclosed bracket text at the end of an LLM turn.
    pub fn finish(&mut self) -> String {
        self.in_bracket = false;
        std::mem::take(&mut self.pending)
    }
}

fn is_valid_dtmf(ch: char) -> bool {
    ch.is_ascii_digit() || ch == '*' || ch == '#'
}

fn is_valid_reason_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn parse_bracket_tag(candidate: &str) -> Option<PstnControlTag> {
    let trimmed = candidate.trim();
    if trimmed.eq_ignore_ascii_case("[END_CALL]") {
        return Some(PstnControlTag::EndCall { reason: None });
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("[END_CALL:") {
        if let Some(reason_raw) = rest.strip_suffix(']') {
            if !reason_raw.is_empty()
                && reason_raw.len() <= 20
                && reason_raw.chars().all(is_valid_reason_char)
            {
                return Some(PstnControlTag::EndCall {
                    reason: Some(reason_raw.to_ascii_lowercase()),
                });
            }
        }
    }
    if trimmed.len() == 8 {
        if let Some(rest) = upper.strip_prefix("[DTMF:") {
            if let Some(digit_str) = rest.strip_suffix(']') {
                let mut chars = digit_str.chars();
                if let (Some(d), None) = (chars.next(), chars.next()) {
                    if is_valid_dtmf(d) {
                        return Some(PstnControlTag::Dtmf(d));
                    }
                }
            }
        }
    }
    None
}

fn is_possible_tag_prefix(buf: &str) -> bool {
    let upper = buf.to_ascii_uppercase();
    if "[END_CALL]".starts_with(&upper) || "[END_CALL:".starts_with(&upper) {
        return true;
    }
    if let Some(after_colon) = upper.strip_prefix("[END_CALL:") {
        let body = after_colon.strip_suffix(']').unwrap_or(after_colon);
        return body.len() <= 20 && body.chars().all(is_valid_reason_char);
    }
    let dtmf_head = "[DTMF:";
    if upper.len() <= dtmf_head.len() {
        return dtmf_head.starts_with(&upper);
    }
    if let Some(after_colon) = upper.strip_prefix(dtmf_head) {
        let mut chars = after_colon.chars();
        if let Some(first) = chars.next() {
            if !is_valid_dtmf(first) {
                return false;
            }
            return match chars.next() {
                None => true,
                Some(']') => chars.next().is_none(),
                Some(_) => false,
            };
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_split_end_call_and_dtmf_tags_across_single_byte_tokens() {
        let input = "好的，我先按零转人工[DTMF:0]，谢谢再见[END_CALL]";
        let mut filter = ControlTagStreamFilter::new();
        let mut spoken = String::new();
        let mut tags = Vec::new();
        for ch in input.chars() {
            let mut s = String::new();
            s.push(ch);
            let res = filter.push(&s);
            spoken.push_str(&res.spoken_text);
            tags.extend(res.tags);
        }
        spoken.push_str(&filter.finish());

        assert_eq!(spoken, "好的，我先按零转人工，谢谢再见");
        assert_eq!(
            tags,
            vec![
                PstnControlTag::Dtmf('0'),
                PstnControlTag::EndCall { reason: None }
            ]
        );
    }

    #[test]
    fn parses_end_call_with_semantic_reason_and_preserves_normal_brackets() {
        let mut filter = ControlTagStreamFilter::new();
        let r1 = filter.push("[备注] 好的[END_CALL:carrier]");
        let r2 = filter.push("留言结束[END_CALL:voicemail]");
        assert_eq!(r1.spoken_text, "[备注] 好的");
        assert_eq!(
            r1.tags,
            vec![PstnControlTag::EndCall {
                reason: Some("carrier".to_string())
            }]
        );
        assert_eq!(r2.spoken_text, "留言结束");
        assert_eq!(
            r2.tags,
            vec![PstnControlTag::EndCall {
                reason: Some("voicemail".to_string())
            }]
        );
    }

    #[test]
    fn supports_star_and_hash_dtmf_and_rejects_invalid_digits() {
        let mut filter = ControlTagStreamFilter::new();
        let res = filter.push("[DTMF:*][DTMF:#][DTMF:A]");
        assert_eq!(res.spoken_text, "[DTMF:A]");
        assert_eq!(
            res.tags,
            vec![PstnControlTag::Dtmf('*'), PstnControlTag::Dtmf('#')]
        );
    }
}
