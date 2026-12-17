//! Pure formatting and archival summary domain helpers for PSTN phone calls.

use super::policy::{mask_phone_for_log, ActivePstnCallRecord};

pub const KICKOFF_NOTE_PREFIX: &str = "📞 【发起 AI 代打电话】";
pub const ARCHIVE_SUMMARY_PREFIX: &str = "📋 【代打电话归档】";

/// Returns `true` when `content` is a UI-only PSTN metadata card (kickoff or archive)
/// that must NEVER be injected into LLM conversation history.
pub fn is_pstn_ui_card_message(content: &str) -> bool {
    let trimmed = content.trim_start();
    trimmed.starts_with(KICKOFF_NOTE_PREFIX) || trimmed.starts_with(ARCHIVE_SUMMARY_PREFIX)
}

pub fn build_call_thread_title(contact_name: &str, phone_number: &str) -> String {
    if contact_name.trim().is_empty() {
        format!("📞 代打电话 · {}", mask_phone_for_log(phone_number))
    } else {
        format!("📞 代打电话 · {}", contact_name.trim())
    }
}

pub fn build_kickoff_note(contact_name: &str, phone_number: &str, objective: &str) -> String {
    if contact_name.trim().is_empty() {
        format!(
            "{KICKOFF_NOTE_PREFIX}\n- 号码：{phone_number}\n- 沟通目标：{objective}"
        )
    } else {
        format!(
            "{KICKOFF_NOTE_PREFIX}\n- 联系人：{contact_name}（{phone_number}）\n- 沟通目标：{objective}"
        )
    }
}

pub fn humanize_end_reason(reason: &str) -> &'static str {
    match reason.trim() {
        "ai_completed" => "AI 沟通完毕自动礼貌挂机",
        "user_hangup" => "机主主动挂断",
        "no_answer_or_rejected" => "对方未接听或拒接",
        "no_answer_timeout" => "响铃超时无人接听，已自动挂机",
        "carrier_no_answer" => "运营商提示无人接听/关机/占线，已自动挂机",
        "voicemail" => "遇到语音信箱或对方 AI 秘书，已自动挂机",
        "remote_or_local_hangup" => "通话正常挂断",
        "max_duration_exceeded" => "达到 15 分钟安全时长上限",
        "bluetooth_disconnected" | "rfcomm_closed" => "蓝牙连接断开",
        "livekit_disconnected" => "实时语音房间连接中断",
        _ => "通话结束",
    }
}

pub fn format_call_archive_summary(
    rec: &ActivePstnCallRecord,
    state: &str,
    reason: &str,
    duration_ms: u64,
    conversation_turns: usize,
) -> String {
    let dur_secs = duration_ms / 1000;
    let target = if rec.contact_name.trim().is_empty() {
        mask_phone_for_log(&rec.phone_number)
    } else {
        format!(
            "{}（{}）",
            rec.contact_name.trim(),
            mask_phone_for_log(&rec.phone_number)
        )
    };
    let status_label = if state == "failed" {
        "呼叫未接通/失败"
    } else if dur_secs == 0 && conversation_turns == 0 {
        "未接通即结束"
    } else {
        "通话已完成"
    };
    format!(
        "📋 【代打电话归档】\n- 状态：{status_label}（{reason_label}）\n- 对象：{target}\n- 接通时长：{dur_secs} 秒（共记录 {conversation_turns} 条对话轮次）\n- 任务目标：{obj}",
        reason_label = humanize_end_reason(reason),
        obj = rec.objective,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record() -> ActivePstnCallRecord {
        ActivePstnCallRecord {
            call_id: "call_1".to_string(),
            user_id: "u1".to_string(),
            thread_id: "th1".to_string(),
            room_name: "pstn_1".to_string(),
            phone_number: "13800138000".to_string(),
            contact_name: "张师傅".to_string(),
            objective: "快递放门口".to_string(),
            summary_archived: false,
        }
    }

    #[test]
    fn formats_unanswered_and_completed_call_summaries() {
        let rec = sample_record();
        let failed = format_call_archive_summary(&rec, "failed", "no_answer_timeout", 0, 0);
        assert!(failed.contains("呼叫未接通/失败"));
        assert!(failed.contains("响铃超时无人接听"));
        assert!(failed.contains("138****8000"));

        let carrier = format_call_archive_summary(&rec, "failed", "carrier_no_answer", 3000, 1);
        assert!(carrier.contains("运营商提示无人接听"));

        let ok = format_call_archive_summary(&rec, "ended", "ai_completed", 42_500, 6);
        assert!(ok.contains("通话已完成"));
        assert!(ok.contains("接通时长：42 秒"));
        assert!(ok.contains("共记录 6 条对话轮次"));

        let kickoff = build_kickoff_note("张师傅", "13800138000", "快递放门口");
        assert!(is_pstn_ui_card_message(&kickoff));
        assert!(is_pstn_ui_card_message(&ok));
        assert!(!is_pstn_ui_card_message("喂，你在干嘛啊"));
    }
}
