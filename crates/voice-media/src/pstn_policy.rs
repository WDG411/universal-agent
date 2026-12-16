//! Driver-agnostic PSTN call lifecycle gate & carrier prompt detection policies.
//!
//! Shared across all `PstnDriver` transports (Bluetooth HFP, USB VoLTE modem, Mock) so
//! `voice-media` enforces identical safety invariants regardless of hardware backend:
//! - Monotonic lifecycle state (`Unanswered` -> `Active` -> `Ended`): once ended, late
//!   `call_active` frames can never reopen audio ingestion or LLM turn generation.
//! - Carrier automated failure prompt detection (unanswered, powered off, busy, invalid
//!   number) triggers immediate hangup instead of conversing with network recordings.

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

/// Structured classification for detected carrier automated failure prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarrierPromptKind {
    NoAnswer,
    PoweredOff,
    Busy,
    Unreachable,
    InvalidOrSuspended,
}

impl CarrierPromptKind {
    pub fn hangup_reason(self) -> &'static str {
        let _ = self;
        "carrier_no_answer"
    }
}

/// Detects unambiguous carrier automated failure announcements (Chinese & English)
/// in PSTN ASR transcripts. Conservative patterns avoid false positives on natural speech.
pub fn detect_carrier_failure_prompt(text: &str) -> Option<CarrierPromptKind> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    const NO_ANSWER_ZH: &[&str] = &["暂时无人接听", "无人接听，请", "无人接听请"];
    if NO_ANSWER_ZH.iter().any(|p| trimmed.contains(p)) {
        return Some(CarrierPromptKind::NoAnswer);
    }

    const POWERED_OFF_ZH: &[&str] = &["电话已关机", "号码已关机", "用户已关机", "手机已关机"];
    if POWERED_OFF_ZH.iter().any(|p| trimmed.contains(p)) {
        return Some(CarrierPromptKind::PoweredOff);
    }

    const BUSY_ZH: &[&str] = &["正在通话中", "用户正忙"];
    if BUSY_ZH.iter().any(|p| trimmed.contains(p)) {
        return Some(CarrierPromptKind::Busy);
    }

    const UNREACHABLE_ZH: &[&str] = &["暂时无法接通", "无法接通，请", "无法接通请", "不在服务区"];
    if UNREACHABLE_ZH.iter().any(|p| trimmed.contains(p)) {
        return Some(CarrierPromptKind::Unreachable);
    }

    const INVALID_ZH: &[&str] = &["是空号", "为空号", "已停机", "暂停服务", "请核对后再拨"];
    if INVALID_ZH.iter().any(|p| trimmed.contains(p)) {
        return Some(CarrierPromptKind::InvalidOrSuspended);
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("subscriber you dialed")
        || lower.contains("number you have dialed")
        || lower.contains("the number you dialed")
        || lower.contains("user you dialed")
    {
        return Some(CarrierPromptKind::NoAnswer);
    }
    if lower.contains("is powered off") {
        return Some(CarrierPromptKind::PoweredOff);
    }
    if lower.contains("cannot be reached") || lower.contains("temporarily unavailable") {
        return Some(CarrierPromptKind::Unreachable);
    }
    None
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
        assert!(!gate.mark_ended()); // idempotent
        assert!(gate.is_audio_gated(true));
        // Terminal Ended state cannot be reopened by a late call_active packet.
        assert!(!gate.mark_active());
        assert!(gate.is_ended());
        assert!(gate.is_audio_gated(true));
    }

    #[test]
    fn detects_carrier_failure_prompts_without_matching_human_speech() {
        assert_eq!(
            detect_carrier_failure_prompt("您好，您拨打的号码暂时无人接听。"),
            Some(CarrierPromptKind::NoAnswer)
        );
        assert_eq!(
            detect_carrier_failure_prompt("您拨打的电话已关机，请稍后再拨"),
            Some(CarrierPromptKind::PoweredOff)
        );
        assert_eq!(
            detect_carrier_failure_prompt("您拨打的电话正在通话中"),
            Some(CarrierPromptKind::Busy)
        );
        assert_eq!(
            detect_carrier_failure_prompt("The subscriber you dialed is no answer."),
            Some(CarrierPromptKind::NoAnswer)
        );
        assert_eq!(detect_carrier_failure_prompt("您好，请问哪位？"), None);
        assert_eq!(detect_carrier_failure_prompt("我一会儿给你回电话"), None);
    }
}
