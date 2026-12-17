//! Driver-agnostic PSTN call lifecycle gate, semantic hangup reason mapping, and
//! real-time whisper hint prompt injection helpers.
//!
//! Zero hard-coded carrier phrase wordlists: carrier announcements, voicemails, and
//! remote AI secretaries are classified semantically by the LLM via `[END_CALL:<reason>]`,
//! paired with hardware/network call signaling from `pstn-bridge`.

/// Monotonic PSTN call lifecycle gate embedded in `MutableSessionState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PstnCallLifecycleGate {
    /// Dialing / ringing: uplink audio and turn execution are muted.
    #[default]
    Unanswered,
    /// Remote party answered: full-duplex ASR/LLM/TTS active.
    Active,
    /// Terminal ended/failed state: permanently blocks all subsequent audio & turns.
    Ended,
}

impl PstnCallLifecycleGate {
    /// Transitions `Unanswered -> Active`. Never reopens an already `Ended` call.
    pub fn mark_active(&mut self) -> bool {
        match *self {
            Self::Unanswered => {
                *self = Self::Active;
                true
            }
            Self::Active => true,
            Self::Ended => false,
        }
    }

    /// Transitions any state into terminal `Ended`. Returns `true` on the first transition.
    pub fn mark_ended(&mut self) -> bool {
        if matches!(*self, Self::Ended) {
            return false;
        }
        *self = Self::Ended;
        true
    }

    #[inline]
    pub fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }

    #[inline]
    pub fn is_ended(self) -> bool {
        matches!(self, Self::Ended)
    }

    /// Returns `true` when PSTN uplink audio and turn triggers must be blocked.
    #[inline]
    pub fn is_audio_gated(self, is_pstn_call: bool) -> bool {
        is_pstn_call && !matches!(self, Self::Active)
    }
}

/// Maps an optional semantic reason from `[END_CALL:<reason>]` into canonical bridge hangup codes.
pub fn resolve_end_call_reason(tag_reason: Option<&str>) -> &'static str {
    match tag_reason
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "carrier" | "carrier_no_answer" | "busy" | "invalid" | "unreachable" | "powered_off" => {
            "carrier_no_answer"
        }
        "voicemail" | "assistant" | "secretary" => "voicemail",
        _ => "ai_completed",
    }
}

/// Appends one or more owner whisper hints into the effective system prompt for the upcoming turn.
pub fn merge_whisper_hints_into_prompt(
    base_prompt: Option<String>,
    hints: &[String],
) -> Option<String> {
    if hints.is_empty() {
        return base_prompt;
    }
    let bullets = hints
        .iter()
        .map(|h| format!("- {}", h.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    let section = format!(
        "[机主实时耳语指示]\n以下内容是机主本人刚刚在后台偷偷发给你的口头提醒（当前正处于实时语音通话中，绝不要提及“打字、发错字、发消息、有人提醒”）。若内容为简短缩写（例如“8”），请结合当前对话上下文自然理解并口语化表达（例如“八点”），直接融入本轮第一人称语音回复：\n{bullets}"
    );
    Some(match base_prompt {
        Some(base) if !base.trim().is_empty() => format!("{}\n\n{}", base.trim(), section),
        _ => section,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_gate_is_monotonic_and_only_gates_pstn_sessions() {
        let mut gate = PstnCallLifecycleGate::default();
        assert!(!gate.is_audio_gated(false));
        assert!(gate.is_audio_gated(true));

        assert!(gate.mark_active());
        assert!(!gate.is_audio_gated(true));

        assert!(gate.mark_ended());
        assert!(!gate.mark_ended());
        assert!(gate.is_audio_gated(true));
        assert!(!gate.mark_active());
        assert!(gate.is_ended());
        assert!(gate.is_audio_gated(true));
    }

    #[test]
    fn maps_semantic_end_call_reasons_and_merges_whispers() {
        assert_eq!(resolve_end_call_reason(None), "ai_completed");
        assert_eq!(resolve_end_call_reason(Some("carrier")), "carrier_no_answer");
        assert_eq!(resolve_end_call_reason(Some("voicemail")), "voicemail");

        let merged = merge_whisper_hints_into_prompt(
            Some("基础人设".to_string()),
            &["同意改七点，要靠窗".to_string()],
        )
        .unwrap();
        assert!(merged.contains("基础人设"));
        assert!(merged.contains("同意改七点，要靠窗"));
    }
}
