//! Conversation context window trimming, layered system/voice prompts, and auto-title helpers.
//!
//! Aligned from the pre-Rust `runs/engine/{history,prompts}` and `conversations/service`
//! designs without introducing external dependencies or global locks.

/// A lightweight role/content message tuple used for context trimming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMessage {
    pub role: String,
    pub content: String,
}

impl ContextMessage {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
        }
    }
}

/// Budget limits for trimming conversation history before calling an upstream LLM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryBudget {
    pub max_messages: usize,
    pub max_chars: usize,
}

impl HistoryBudget {
    /// Default budget for standard text chat (up to 12 turns / 24k chars).
    pub const fn text() -> Self {
        Self {
            max_messages: 24,
            max_chars: 24_000,
        }
    }

    /// Tighter budget for real-time voice calls (up to 4 turns / 4k chars) for minimal TTFA.
    pub const fn voice() -> Self {
        Self {
            max_messages: 8,
            max_chars: 4_000,
        }
    }
}

/// Resolves the effective system prompt for a turn without any hardcoded overrides.
///
/// Priority:
/// 1. Explicit per-turn `custom_prompt` (e.g. PSTN 4-layer prompt assembled from Console settings).
/// 2. Admin-configured `configured_prompt` loaded from Console `system_prompts`.
/// 3. `None` if neither is provided (or if an admin explicitly cleared the prompt).
pub fn build_system_prompt(
    custom_prompt: Option<&str>,
    configured_prompt: Option<&str>,
) -> Option<String> {
    if let Some(custom) = custom_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(custom.to_string());
    }
    configured_prompt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Trims conversation history to stay within `budget`, always preserving leading `system`
/// messages and the most recent non-system message (even if it exceeds `max_chars`).
pub fn trim_history_by_budget(
    messages: &[ContextMessage],
    budget: HistoryBudget,
) -> Vec<ContextMessage> {
    if messages.is_empty() {
        return Vec::new();
    }

    let mut system_msgs: Vec<ContextMessage> = Vec::new();
    let mut non_system: Vec<&ContextMessage> = Vec::new();
    for m in messages {
        if m.role == "system" {
            system_msgs.push(m.clone());
        } else {
            non_system.push(m);
        }
    }

    if non_system.is_empty() {
        return system_msgs;
    }

    let mut kept_rev: Vec<ContextMessage> = Vec::new();
    let mut used_chars: usize = 0;

    for (idx, msg) in non_system.iter().rev().enumerate() {
        let msg_chars = msg.content.chars().count();
        if idx == 0 {
            // Always keep the latest turn so the LLM has the user's immediate prompt.
            kept_rev.push((*msg).clone());
            used_chars += msg_chars;
            continue;
        }
        if kept_rev.len() >= budget.max_messages {
            break;
        }
        if used_chars + msg_chars > budget.max_chars {
            break;
        }
        kept_rev.push((*msg).clone());
        used_chars += msg_chars;
    }

    kept_rev.reverse();
    system_msgs.extend(kept_rev);
    system_msgs
}

/// Builds a compact prompt for automatic short conversation title generation using the
/// admin-configured `auto_title` system prompt (no hardcoded prompt text in `ai-runtime`).
pub fn build_auto_title_messages(
    system_prompt: &str,
    user_text: &str,
    assistant_text: &str,
) -> Vec<ContextMessage> {
    let u: String = user_text.trim().chars().take(240).collect();
    let a: String = assistant_text.trim().chars().take(240).collect();
    let mut msgs = Vec::with_capacity(2);
    let sys = system_prompt.trim();
    if !sys.is_empty() {
        msgs.push(ContextMessage::new("system", sys));
    }
    msgs.push(ContextMessage::new(
        "user",
        format!("用户：{}\n助手：{}", u, a),
    ));
    msgs
}

/// Cleans an LLM-generated conversation title (strips quotes, newlines, markdown, trailing punctuation)
/// and caps length at 24 characters. Returns `None` if nothing usable remains.
pub fn sanitize_generated_title(raw: &str) -> Option<String> {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let cleaned = first_line
        .trim_start_matches(|c: char| matches!(c, '#' | '-' | '*' | ' ' | '\t'))
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '`' | '“' | '”' | '‘' | '’' | '《' | '》' | '【' | '】'
            )
        })
        .trim_end_matches(|c: char| matches!(c, '。' | '.' | '！' | '!' | '？' | '?' | '；' | ';'))
        .trim();
    if cleaned.is_empty() {
        return None;
    }
    let capped: String = cleaned.chars().take(24).collect();
    Some(capped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_old_messages_while_preserving_system_and_latest_turn() {
        let msgs = vec![
            ContextMessage::new("system", "sys"),
            ContextMessage::new("user", "old-1"),
            ContextMessage::new("assistant", "old-2"),
            ContextMessage::new("user", "recent-1"),
            ContextMessage::new("assistant", "recent-2"),
            ContextMessage::new("user", "latest"),
        ];
        let trimmed = trim_history_by_budget(
            &msgs,
            HistoryBudget {
                max_messages: 3,
                max_chars: 100,
            },
        );
        let contents: Vec<&str> = trimmed.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(contents, vec!["sys", "recent-1", "recent-2", "latest"]);
    }

    #[test]
    fn custom_prompt_takes_precedence_and_empty_yields_none() {
        assert_eq!(
            build_system_prompt(Some("  pstn custom prompt  "), Some("voice prompt")),
            Some("pstn custom prompt".to_string())
        );
        assert_eq!(
            build_system_prompt(None, Some("  voice prompt  ")),
            Some("voice prompt".to_string())
        );
        assert_eq!(build_system_prompt(Some("   "), Some("   ")), None);
        assert_eq!(build_system_prompt(None, None), None);
    }

    #[test]
    fn sanitizes_generated_title_cleanly() {
        assert_eq!(
            sanitize_generated_title("  “Rust 状态图设计。” \n多余说明"),
            Some("Rust 状态图设计".to_string())
        );
        assert_eq!(sanitize_generated_title("   "), None);
    }
}
