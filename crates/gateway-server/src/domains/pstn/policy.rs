//! PSTN safety policy: emergency number hard-blocking, carrier anti-ban sliding-window
//! rate limiting, single-use HITL call proposals, and active call ownership registry.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PROPOSAL_TTL: Duration = Duration::from_secs(600);
const MAX_CALLS_PER_MIN: usize = 2;
const MAX_CALLS_PER_HOUR: usize = 12;

const BLOCKED_EMERGENCY_NUMBERS: &[&str] = &[
    "110", "119", "120", "122", "112", "911", "999", "12110", "12345", "96110",
];

#[derive(Debug, Clone)]
pub struct PstnCallProposal {
    pub proposal_id: String,
    pub user_id: String,
    pub thread_id: Option<String>,
    pub persona_id: Option<String>,
    pub phone_number: String,
    pub contact_name: String,
    pub objective: String,
    pub extra_context: String,
    pub opening_line: String,
    pub opening_line_source: String,
    pub voice_id: String,
    pub speed: f64,
    pub created_at: Instant,
}

#[derive(Debug, Clone)]
pub struct CreateProposalInput {
    pub user_id: String,
    pub thread_id: Option<String>,
    pub persona_id: Option<String>,
    pub phone_number: String,
    pub contact_name: String,
    pub objective: String,
    pub extra_context: String,
    pub opening_line: String,
    pub opening_line_source: String,
    pub voice_id: String,
    pub speed: f64,
}

#[derive(Debug, Clone)]
pub struct ActivePstnCallRecord {
    pub call_id: String,
    pub user_id: String,
    pub thread_id: String,
    pub room_name: String,
    pub phone_number: String,
    pub contact_name: String,
    pub objective: String,
    pub summary_archived: bool,
}

struct PstnRuntimeRegistry {
    proposals: HashMap<String, PstnCallProposal>,
    call_timestamps: HashMap<String, Vec<Instant>>,
    active_calls: HashMap<String, ActivePstnCallRecord>,
    archived_call_ids: HashSet<String>,
}

fn registry() -> &'static Mutex<PstnRuntimeRegistry> {
    static REG: OnceLock<Mutex<PstnRuntimeRegistry>> = OnceLock::new();
    REG.get_or_init(|| {
        Mutex::new(PstnRuntimeRegistry {
            proposals: HashMap::new(),
            call_timestamps: HashMap::new(),
            active_calls: HashMap::new(),
            archived_call_ids: HashSet::new(),
        })
    })
}

fn next_seq() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Normalizes phone number and enforces hard emergency/special-service blocklist.
pub fn validate_and_normalize_pstn_number(raw: &str) -> Result<String, (u16, &'static str, String)> {
    let mut normalized = String::new();
    for (idx, ch) in raw.trim().chars().enumerate() {
        if ch.is_ascii_digit() {
            normalized.push(ch);
        } else if ch == '+' && idx == 0 {
            normalized.push(ch);
        } else if matches!(ch, ' ' | '-' | '(' | ')') {
            continue;
        } else {
            return Err((
                400,
                "INVALID_PHONE_NUMBER",
                format!("电话号码包含非法字符 '{}'", ch),
            ));
        }
    }

    let digits_only: String = normalized.chars().filter(|c| c.is_ascii_digit()).collect();
    if !(3..=20).contains(&digits_only.len()) {
        return Err((
            400,
            "INVALID_PHONE_NUMBER",
            "电话号码长度需在 3–20 位数字之间".to_string(),
        ));
    }

    let stripped_cc = digits_only
        .strip_prefix("86")
        .filter(|rest| rest.len() >= 3)
        .or_else(|| digits_only.strip_prefix("0086").filter(|rest| rest.len() >= 3))
        .unwrap_or(&digits_only);

    for &blocked in BLOCKED_EMERGENCY_NUMBERS {
        if digits_only == blocked
            || stripped_cc == blocked
            || (stripped_cc.starts_with('0')
                && stripped_cc.len() <= 7
                && stripped_cc.ends_with(blocked))
        {
            return Err((
                403,
                "FORBIDDEN_EMERGENCY_NUMBER",
                format!("安全策略禁止向紧急救援或政务特服号码（{}）发起 AI 外呼", blocked),
            ));
        }
    }

    Ok(normalized)
}

pub fn mask_phone_for_log(phone: &str) -> String {
    let chars: Vec<char> = phone.chars().collect();
    if chars.len() >= 11 {
        let head: String = chars[..3].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{}****{}", head, tail)
    } else {
        phone.to_string()
    }
}

pub fn preview_rate_limit(user_id: &str) -> Result<(), String> {
    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let list = guard.call_timestamps.entry(user_id.to_string()).or_default();
    list.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(3600));
    let last_min = list
        .iter()
        .filter(|t| now.saturating_duration_since(**t) < Duration::from_secs(60))
        .count();
    if last_min >= MAX_CALLS_PER_MIN {
        return Err("外呼过于频繁（保号限制：每分钟最多 2 通），请稍候再试".to_string());
    }
    if list.len() >= MAX_CALLS_PER_HOUR {
        return Err("已触发每小时外呼上限（保号限制：每小时最多 12 通），请稍后再试".to_string());
    }
    Ok(())
}

/// Records a call rate-limit slot (used when consuming a DB-persisted proposal after restart).
pub fn record_rate_limit_slot(user_id: &str) -> Result<(), (u16, &'static str, String)> {
    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let list = guard.call_timestamps.entry(user_id.to_string()).or_default();
    list.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(3600));
    let last_min = list
        .iter()
        .filter(|t| now.saturating_duration_since(**t) < Duration::from_secs(60))
        .count();
    if last_min >= MAX_CALLS_PER_MIN || list.len() >= MAX_CALLS_PER_HOUR {
        return Err((
            429,
            "PSTN_RATE_LIMITED",
            "外呼触发频控保护（每分钟最多 2 通 / 每小时最多 12 通）".to_string(),
        ));
    }
    list.push(now);
    Ok(())
}

pub fn create_proposal(input: CreateProposalInput) -> PstnCallProposal {
    let now_secs = crate::crypto::unix_now_secs();
    let proposal_id = format!("prop_{}_{}", now_secs, next_seq());
    let prop = PstnCallProposal {
        proposal_id: proposal_id.clone(),
        user_id: input.user_id,
        thread_id: input.thread_id,
        persona_id: input.persona_id,
        phone_number: input.phone_number,
        contact_name: input.contact_name,
        objective: input.objective,
        extra_context: input.extra_context,
        opening_line: input.opening_line,
        opening_line_source: input.opening_line_source,
        voice_id: input.voice_id,
        speed: input.speed,
        created_at: Instant::now(),
    };
    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    guard
        .proposals
        .retain(|_, p| p.created_at.elapsed() < PROPOSAL_TTL);
    guard.proposals.insert(proposal_id, prop.clone());
    prop
}

/// Atomically consumes a HITL proposal and records a rate-limit call slot.
pub fn consume_proposal_and_record_call(
    proposal_id: &str,
    user_id: &str,
) -> Result<PstnCallProposal, (u16, &'static str, String)> {
    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    guard
        .proposals
        .retain(|_, p| p.created_at.elapsed() < PROPOSAL_TTL);
    let Some(prop) = guard.proposals.get(proposal_id).cloned() else {
        return Err((
            404,
            "PROPOSAL_EXPIRED_OR_USED",
            "外呼确认单已过期或已使用，请重新确认后再拨打".to_string(),
        ));
    };
    if prop.user_id != user_id {
        return Err((403, "FORBIDDEN", "无权使用他人的外呼确认单".to_string()));
    }

    let now = Instant::now();
    let list = guard.call_timestamps.entry(user_id.to_string()).or_default();
    list.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(3600));
    let last_min = list
        .iter()
        .filter(|t| now.saturating_duration_since(**t) < Duration::from_secs(60))
        .count();
    if last_min >= MAX_CALLS_PER_MIN || list.len() >= MAX_CALLS_PER_HOUR {
        return Err((
            429,
            "PSTN_RATE_LIMITED",
            "外呼触发频控保护（每分钟最多 2 通 / 每小时最多 12 通）".to_string(),
        ));
    }

    list.push(now);
    guard.proposals.remove(proposal_id);
    Ok(prop)
}

pub fn register_active_call(record: ActivePstnCallRecord) {
    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    guard.active_calls.insert(record.call_id.clone(), record);
}

pub fn verify_call_owner(
    call_id: Option<&str>,
    user_id: &str,
    is_admin: bool,
) -> Result<Option<ActivePstnCallRecord>, (u16, &'static str, String)> {
    let guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cid) = call_id.filter(|s| !s.trim().is_empty()) {
        if let Some(rec) = guard.active_calls.get(cid) {
            if !is_admin && rec.user_id != user_id {
                return Err((403, "FORBIDDEN", "无权操控他人的通话".to_string()));
            }
            return Ok(Some(rec.clone()));
        }
        return Ok(None);
    }
    let found = guard
        .active_calls
        .values()
        .find(|r| is_admin || r.user_id == user_id)
        .cloned();
    Ok(found)
}

/// Marks a call as ended and returns its record at most once for post-call summary archiving.
pub fn claim_call_for_summary(call_id: &str) -> Option<ActivePstnCallRecord> {
    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    if !guard.archived_call_ids.insert(call_id.to_string()) {
        guard.active_calls.remove(call_id);
        return None;
    }
    if guard.archived_call_ids.len() > 1024 {
        guard.archived_call_ids.clear();
        guard.archived_call_ids.insert(call_id.to_string());
    }
    let mut rec = guard.active_calls.remove(call_id)?;
    rec.summary_archived = true;
    Some(rec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_emergency_numbers_including_country_and_area_prefixes() {
        assert!(validate_and_normalize_pstn_number("110").is_err());
        assert!(validate_and_normalize_pstn_number("+86 119").is_err());
        assert!(validate_and_normalize_pstn_number("010-120").is_err());
        assert!(validate_and_normalize_pstn_number("96110").is_err());
        assert_eq!(
            validate_and_normalize_pstn_number("138-0013-8000").unwrap(),
            "13800138000"
        );
    }

    #[test]
    fn proposal_is_single_use_and_owner_bound() {
        let p = create_proposal(CreateProposalInput {
            user_id: "u_test_1".to_string(),
            thread_id: None,
            persona_id: None,
            phone_number: "13800138000".to_string(),
            contact_name: "张师傅".to_string(),
            objective: "快递放门口".to_string(),
            extra_context: String::new(),
            opening_line: "喂张师傅你好，快递麻烦放门口就行。".to_string(),
            opening_line_source: "template".to_string(),
            voice_id: "local:cosyvoice2:my_voice".to_string(),
            speed: 1.0,
        });
        assert!(consume_proposal_and_record_call(&p.proposal_id, "other_user").is_err());
        assert!(consume_proposal_and_record_call(&p.proposal_id, "u_test_1").is_ok());
        assert!(consume_proposal_and_record_call(&p.proposal_id, "u_test_1").is_err());
    }
}
