//! PSTN safety policy: emergency number hard-blocking, carrier anti-ban sliding-window
//! rate limiting, single-use HITL call proposals, and phone-call System Prompt builder.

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
    pub phone_number: String,
    pub contact_name: String,
    pub objective: String,
    pub opening_line: String,
    pub voice_id: String,
    pub speed: f64,
    pub created_at: Instant,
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

pub fn create_proposal(
    user_id: &str,
    thread_id: Option<String>,
    phone_number: String,
    contact_name: String,
    objective: String,
    opening_line: String,
    voice_id: String,
    speed: f64,
) -> PstnCallProposal {
    let now_secs = crate::crypto::unix_now_secs();
    let proposal_id = format!("prop_{}_{}", now_secs, next_seq());
    let prop = PstnCallProposal {
        proposal_id: proposal_id.clone(),
        user_id: user_id.to_string(),
        thread_id,
        phone_number,
        contact_name,
        objective,
        opening_line,
        voice_id,
        speed,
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

pub fn build_default_opening_line(contact_name: &str, objective: &str) -> String {
    let clean_obj = objective.trim().trim_end_matches(['。', '！', '!', '.']);
    let name = contact_name.trim();
    if name.is_empty() {
        format!("您好，我是机主本人的语音助手，帮他跟您说一下：{}。", clean_obj)
    } else {
        format!(
            "您好，请问是{}吗？我是机主本人的语音助手，帮他跟您说一下：{}。",
            name, clean_obj
        )
    }
}

pub fn build_pstn_system_prompt(
    contact_name: &str,
    phone_number: &str,
    objective: &str,
    opening_line: &str,
) -> String {
    let target_desc = if contact_name.trim().is_empty() {
        mask_phone_for_log(phone_number)
    } else {
        format!("{}（{}）", contact_name.trim(), mask_phone_for_log(phone_number))
    };
    format!(
        "你正在替机主本人拨打一通真实的电话。请严格遵守以下电话沟通准则：\n\
         1. 【呼叫对象】：{target_desc}\n\
         2. 【本次通话唯一目标】：{objective}\n\
         3. 【已设定的首句开场白】：{opening_line}\n\
         4. 【口语化与短句铁律】：每次回复必须像真人打电话一样自然、礼貌、极简（每次只说 1–2 句短话，不超过 45 个字），严禁输出任何 Markdown 符号、列表或书面长文。\n\
         5. 【身份诚实】：你代表机主本人沟通，绝不冒充公检法、银行或官方机构，也绝不说“我是大语言模型/有什么可以帮您”等客服套话。\n\
         6. 【自动按键（IVR）】：如果听到语音导航提示按键（如“转人工请按0”），请直接在回复中输出 `[DTMF:0]`（仅限 `0-9`、`*`、`#`），不要朗读方括号。\n\
         7. 【礼貌挂机】：当沟通目标已经达成、对方明确表态，或对方表示打错了/不方便时，简短礼貌道别（如“好的，太感谢您了，再见！”），并在句尾紧跟控制标记 `[END_CALL]`。"
    )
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
        let p = create_proposal(
            "u_test_1",
            None,
            "13800138000".to_string(),
            "张师傅".to_string(),
            "快递放门口".to_string(),
            "您好".to_string(),
            "local:cosyvoice2:my_voice".to_string(),
            1.0,
        );
        assert!(consume_proposal_and_record_call(&p.proposal_id, "other_user").is_err());
        assert!(consume_proposal_and_record_call(&p.proposal_id, "u_test_1").is_ok());
        // Second consumption must fail (replay protection).
        assert!(consume_proposal_and_record_call(&p.proposal_id, "u_test_1").is_err());
    }
}
