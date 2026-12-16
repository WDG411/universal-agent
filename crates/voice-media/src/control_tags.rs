//! Streaming interceptor for PSTN LLM control tags (`[DTMF:X]` and `[END_CALL]`).
//!
//! Operates directly on incremental LLM `delta` chunks BEFORE tokens reach
//! `qwen3_tts` (`bistream_tx`), `ClauseSplitter`, `AssistantToken` subtitles, or
//! PostgreSQL message persistence, guaranteeing control tags are never spoken aloud.

/// Extracted PSTN control action embedded in an assistant reply stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PstnControlTag {
    /// Send a single valid DTMF tone (`0-9`, `*`, `#`) to the PSTN line.
    Dtmf(char),
    /// Politely hang up after the current assistant utterance finishes playing out.
    EndCall,
}

/// Output produced by feeding a single streaming delta into [`ControlTagStreamFilter`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FilteredDelta {
    pub spoken_text: String,
    pub tags: Vec<PstnControlTag>,
}

const MAX_TAG_BUFFER_BYTES: usize = 20;

/// Zero-leakage streaming state machine that strips `[DTMF:0-9*#]` and `[END_CALL]`
/// across arbitrary token chunk boundaries.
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
                // Previous '[' was not closed; flush it as normal text and restart on new '['.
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

            // Fail fast as soon as `pending` cannot possibly be a prefix of `[DTMF:X]` or `[END_CALL]`.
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

fn parse_bracket_tag(candidate: &str) -> Option<PstnControlTag> {
    let trimmed = candidate.trim();
    if trimmed.eq_ignore_ascii_case("[END_CALL]") {
        return Some(PstnControlTag::EndCall);
    }
    if trimmed.len() == 8 {
        let upper = trimmed.to_ascii_uppercase();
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
    if "[END_CALL]".starts_with(&upper) {
        return true;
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
        let mut filter = ControlTagStreamFilter::new();
        let chunks = [
            "好的，请帮我转人工",
            "[",
            "DT",
            "MF:",
            "0",
            "]",
            "，谢谢您，再见！",
            "[END",
            "_CALL",
            "]",
        ];
        let mut spoken = String::new();
        let mut tags = Vec::new();
        for c in chunks {
            let res = filter.push(c);
            spoken.push_str(&res.spoken_text);
            tags.extend(res.tags);
        }
        spoken.push_str(&filter.finish());
        assert_eq!(spoken, "好的，请帮我转人工，谢谢您，再见！");
        assert_eq!(
            tags,
            vec![PstnControlTag::Dtmf('0'), PstnControlTag::EndCall]
        );
    }

    #[test]
    fn releases_non_tag_brackets_immediately_without_swallowing_content() {
        let mut filter = ControlTagStreamFilter::new();
        let r1 = filter.push("请参考[丰巢2号柜]取件码");
        assert_eq!(r1.spoken_text, "请参考[丰巢2号柜]取件码");
        assert!(r1.tags.is_empty());

        let r2 = filter.push("末尾未闭合[END");
        assert_eq!(r2.spoken_text, "末尾未闭合");
        assert_eq!(filter.finish(), "[END");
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
