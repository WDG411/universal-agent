//! ASR mode selection, utterance DTOs, and non-speech / noise hallucination filter.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsrMode {
    Dual,
    Zipformer,
    SenseVoice,
}

impl AsrMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zipformer" | "streaming" | "server_streaming" => Self::Zipformer,
            "sensevoice" | "sensevoice_small" | "offline" | "server_offline" => Self::SenseVoice,
            _ => Self::Dual,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dual => "dual",
            Self::Zipformer => "zipformer",
            Self::SenseVoice => "sensevoice",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalUtterance {
    pub text: String,
    pub lang: String,
    pub emotion: String,
    pub event: String,
    pub engine: String,
    pub speech_ms: u32,
    pub sensevoice_ms: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PipelineFrameResult {
    pub is_speech: bool,
    pub partial: Option<String>,
    pub final_utterance: Option<FinalUtterance>,
}

/// Filters hallucinated punctuation, single-char noise bursts, and SenseVoice non-speech events
/// before they can trigger LLM turns or consume the first-turn greeting fast-path.
#[derive(Debug, Clone, Copy, Default)]
pub struct UtteranceFilter;

impl UtteranceFilter {
    /// Returns `true` when SenseVoice tagged the segment as a non-speech acoustic event
    /// (e.g. `BGM`, `Laughter`, `Applause`, `Cough`, `Sneeze`, `Noise`).
    pub fn is_non_speech_event(event: &str) -> bool {
        let normalized = event
            .trim()
            .trim_matches(|c| matches!(c, '<' | '>' | '|'))
            .trim();
        !normalized.is_empty() && !normalized.eq_ignore_ascii_case("speech")
    }

    /// Returns `true` when the utterance carries meaningful speech worth sending to the LLM.
    pub fn is_valid(text: &str, event: &str) -> bool {
        Self::is_valid_with_mode(text, event, false)
    }

    /// Mode-aware utterance validator: in PSTN mode (`allow_short_backchannels = true`),
    /// relies solely on SenseVoice acoustic event tags (`BGM`/`Cough`/`Noise`/etc.) and
    /// alphanumeric presence so valid single-char phone answers like "嗯/好/行/对" are never dropped.
    pub fn is_valid_with_mode(text: &str, event: &str, allow_short_backchannels: bool) -> bool {
        if Self::is_non_speech_event(event) {
            return false;
        }
        let core: String = text
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .collect();
        if core.is_empty() {
            return false;
        }
        if allow_short_backchannels {
            let mut chars = core.chars();
            if let (Some(first), None) = (chars.next(), chars.next()) {
                return !first.is_ascii();
            }
            return true;
        }
        let mut chars = core.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if chars.next().is_none() {
            if first.is_ascii() {
                return false;
            }
            if matches!(
                first,
                '啊' | '呃'
                    | '额'
                    | '嗯'
                    | '哦'
                    | '唉'
                    | '哎'
                    | '诶'
                    | '呵'
                    | '哈'
                    | '嘿'
                    | '哼'
                    | '唔'
                    | '噢'
                    | '呀'
                    | '哇'
                    | '咦'
                    | '嘶'
                    | '咳'
            ) {
                return false;
            }
        }
        true
    }
}
