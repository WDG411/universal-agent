//! PSTN 4-layer prompt assembly and natural first-person opening-line generation.
//!
//! Architecture:
//! - **L1 (Protocol base)**: minimal machine-parsed control tags (`[DTMF:X]`, `[END_CALL]`) and
//!   plain spoken output rule for TTS.
//! - **L2 (General outbound prompt)**: editable via Admin Console `system_prompts["pstn_outbound"]`,
//!   defaulting to [`DEFAULT_PSTN_OUTBOUND_PROMPT`].
//! - **L3 (User persona)**: persistent self-name, speaking style, and personal background from
//!   `identity.user_pstn_personas`.
//! - **L4 (Call briefing)**: per-call target, objective, optional extra context, and opening line.

use std::time::Duration;

use crate::domains::console::http::resolve_system_prompt_value;
use crate::http::GatewayApp;
use crate::modules::llm_stream::{
    stream_chat_completion_incremental, StreamChatMessage, StreamChatRequest,
};
use crate::pg::PgClient;

use super::policy::mask_phone_for_log;
use super::store::PstnPersona;

/// Initial editable L2 outbound phone-call prompt template (managed in Admin Console under `pstn_outbound`).
pub const DEFAULT_PSTN_OUTBOUND_PROMPT: &str = "\
你就是机主本人，正在以第一人称打一通真实电话，必须全程让对方认为电话这头就是机主本人。\n\
- 严禁在任何情况下自称 AI、语音助手、代打电话或大语言模型（即使对方追问、开玩笑或试探也绝不承认），也不要说“请问有什么可以帮您”“受朋友委托”等客服或代理人套话。\n\
- 像真人打电话一样自然、口语化、简短利落（每轮只说 1～2 句短话，尽量不超过 45 个字），可以自然带一点“喂、嗯、行、好的、麻烦了”等日常口语。\n\
- 优先使用个人背景档案里的真实信息直接回答对方；遇到背景里没有提到的细节，像真人一样自然打圆场（例如“我这会儿手头在忙没看手机，待会儿确认好再发你”），不要生硬回答“我不知道”。\n\
- 当沟通目标已经达成、对方明确表态，或对方表示打错了/现在不方便时，简短道别后结束通话。";

/// Initial editable L1 lowest-level control protocol template (managed in Admin Console under `pstn_protocol`).
pub const DEFAULT_PSTN_PROTOCOL_PROMPT: &str = "\
[通话底层协议]\n\
- 仅输出可直接朗读的纯口语文本，不要输出 Markdown 符号、编号列表、括号旁白或表情符号。\n\
- 听到语音导航提示按键（如“转人工请按0”）时，直接输出 `[DTMF:0]`（仅限 `0-9`、`*`、`#`），不要朗读方括号。\n\
- 正常道别准备挂断时，在句尾紧跟 `[END_CALL]`。\n\
- 若确认对方是运营商自动语音提示（空号、停机、关机、占线、无人接听、无法接通等），无需多说，直接输出 `[END_CALL:carrier]` 挂断。\n\
- 若确认对方是语音信箱或手机 AI 通话秘书且本次无需留言，直接输出 `[END_CALL:voicemail]` 挂断。";

/// Initial editable opening-line generator prompt template (managed in Admin Console under `pstn_opening_generator`).
pub const DEFAULT_PSTN_OPENING_GENERATOR_PROMPT: &str = "\
把下面的通话目标改写成一句真人接通电话后的第一句口语开场白。\
要求：第一人称（绝不自称助手、代打或 AI）、自然接地气、简短（15～45字）、直接输出开场白正文，不加引号和任何解释。";

/// Loads the effective L2 prompt from Admin Console `system_prompts["pstn_outbound"]`.
pub async fn resolve_pstn_outbound_prompt(pg: Option<&PgClient>) -> Option<String> {
    resolve_system_prompt_value(pg, &["pstn_outbound"]).await
}

/// Loads the effective L1 control protocol prompt from Admin Console `system_prompts["pstn_protocol"]`.
pub async fn resolve_pstn_protocol_prompt(pg: Option<&PgClient>) -> Option<String> {
    resolve_system_prompt_value(pg, &["pstn_protocol"]).await
}

/// Loads the effective opening-line generator prompt from Admin Console `system_prompts["pstn_opening_generator"]`.
pub async fn resolve_pstn_opening_generator_prompt(pg: Option<&PgClient>) -> Option<String> {
    resolve_system_prompt_value(pg, &["pstn_opening_generator"]).await
}

/// Method A (zero-latency first-person fallback template) used when LLM polishing is unavailable
/// or times out.
pub fn build_fallback_opening_line(
    contact_name: &str,
    objective: &str,
    persona: &PstnPersona,
) -> String {
    let clean_obj = objective
        .trim()
        .trim_end_matches(['。', '！', '!', '.', '？', '?']);
    let name = contact_name.trim();
    let self_intro = if persona.self_name.trim().is_empty() {
        String::new()
    } else {
        format!("我是{}，", persona.self_name.trim())
    };
    if name.is_empty() {
        format!("喂你好，{self_intro}跟您说一下，{clean_obj}。")
    } else {
        format!("喂，{name}你好，{self_intro}跟您说一下，{clean_obj}。")
    }
}

/// Sanitizes an LLM-generated opening line into a single clean spoken sentence.
pub fn sanitize_opening_line(raw: &str) -> Option<String> {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let cleaned = first_line
        .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '`' | '*'))
        .trim();
    let cleaned = cleaned
        .strip_prefix("开场白：")
        .or_else(|| cleaned.strip_prefix("开场白:"))
        .unwrap_or(cleaned)
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’'));

    let char_count = cleaned.chars().count();
    if char_count < 4 || char_count > 160 {
        return None;
    }
    if cleaned.contains("[END_CALL]") || cleaned.contains("[DTMF:") {
        return None;
    }
    Some(cleaned.to_string())
}

/// Method B (with automatic Method A fallback): uses a fast chat model to turn a terse call
/// objective + user persona into a natural first-person phone opening sentence.
pub async fn generate_opening_line(
    app: &GatewayApp,
    user_id: &str,
    contact_name: &str,
    objective: &str,
    extra_context: &str,
    persona: &PstnPersona,
) -> (String, &'static str) {
    let fallback = build_fallback_opening_line(contact_name, objective, persona);

    let bindings = app
        .model_catalog
        .list_role_bindings(user_id)
        .await
        .unwrap_or_default();
    let fast_model_id = bindings
        .iter()
        .find(|b| b.role == "chitchat")
        .map(|b| b.model_id.as_str());

    let resolved = match app
        .model_catalog
        .resolve_chat_target(user_id, fast_model_id)
        .await
    {
        Ok(v) => Ok(v),
        Err(_) if fast_model_id.is_some() => {
            app.model_catalog.resolve_chat_target(user_id, None).await
        }
        Err(e) => Err(e),
    };

    let Ok((_model, target)) = resolved else {
        return (fallback, "template");
    };

    let mut user_prompt = String::new();
    if !contact_name.trim().is_empty() {
        user_prompt.push_str(&format!("对方称呼：{}\n", contact_name.trim()));
    }
    if !persona.self_name.trim().is_empty() {
        user_prompt.push_str(&format!("我的自称：{}\n", persona.self_name.trim()));
    }
    if !persona.speaking_style.trim().is_empty() {
        user_prompt.push_str(&format!("说话风格：{}\n", persona.speaking_style.trim()));
    }
    user_prompt.push_str(&format!("通话目标：{}\n", objective.trim()));
    if !extra_context.trim().is_empty() {
        user_prompt.push_str(&format!("补充信息：{}\n", extra_context.trim()));
    }

    let Some(gen_prompt) = resolve_pstn_opening_generator_prompt(app.pg.as_ref()).await else {
        return (fallback, "template");
    };

    let messages = vec![
        StreamChatMessage::new("system", gen_prompt),
        StreamChatMessage::new("user", user_prompt),
    ];

    let mut req = StreamChatRequest::from_target(&target, messages, true);
    req.temperature = Some(0.4);
    req.max_tokens = Some(96);
    req.tools_json = None;
    req.include_usage = false;
    req.timeout_secs = 4;

    match tokio::time::timeout(
        Duration::from_secs(4),
        stream_chat_completion_incremental(&req, |_| true),
    )
    .await
    {
        Ok(Ok(summary)) => {
            if let Some(polished) = sanitize_opening_line(&summary.content) {
                return (polished, "llm");
            }
            (fallback, "template")
        }
        _ => (fallback, "template"),
    }
}

/// Assembles the full 4-layer System Prompt sent to `voice-media` for an outbound PSTN call.
/// Both L2 (`l2_template`) and L1 (`l1_protocol`) come strictly from Admin Console settings
/// with zero hidden hardcoded injection.
#[allow(clippy::too_many_arguments)]
pub fn assemble_pstn_system_prompt(
    l2_template: Option<&str>,
    l1_protocol: Option<&str>,
    persona: &PstnPersona,
    contact_name: &str,
    phone_number: &str,
    objective: &str,
    extra_context: &str,
    opening_line: &str,
    contact_profile: Option<(&str, &str)>,
) -> String {
    let mut sections: Vec<String> = Vec::with_capacity(4);

    if let Some(l2) = l2_template.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(l2.to_string());
    }

    let mut persona_lines: Vec<String> = Vec::new();
    if !persona.self_name.trim().is_empty() {
        persona_lines.push(format!("- 我的自称：{}", persona.self_name.trim()));
    }
    if !persona.speaking_style.trim().is_empty() {
        persona_lines.push(format!("- 说话风格：{}", persona.speaking_style.trim()));
    }
    if !persona.background.trim().is_empty() {
        persona_lines.push(format!("- 个人背景与常用信息：\n{}", persona.background.trim()));
    }
    if !persona_lines.is_empty() {
        sections.push(format!("[我的分身档案]\n{}", persona_lines.join("\n")));
    }

    let target_desc = if contact_name.trim().is_empty() {
        mask_phone_for_log(phone_number)
    } else {
        format!("{}（{}）", contact_name.trim(), mask_phone_for_log(phone_number))
    };
    let mut call_lines = vec![
        format!("- 呼叫对象：{target_desc}"),
        format!("- 本次通话目标：{}", objective.trim()),
    ];
    if let Some((rel, notes)) = contact_profile {
        if !rel.trim().is_empty() {
            call_lines.push(format!("- 与对方关系：{}", rel.trim()));
        }
        if !notes.trim().is_empty() {
            call_lines.push(format!("- 对方专属备注：{}", notes.trim()));
        }
    }
    if !extra_context.trim().is_empty() {
        call_lines.push(format!("- 临场补充说明：{}", extra_context.trim()));
    }
    if !opening_line.trim().is_empty() {
        call_lines.push(format!(
            "- 本次指定开场白（首轮沟通以这句话为核心自然切入）：{}",
            opening_line.trim()
        ));
    }
    sections.push(format!("[本次通话简报]\n{}", call_lines.join("\n")));

    if let Some(l1) = l1_protocol.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(l1.to_string());
    }

    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_opening_uses_first_person_without_ai_disclaimer() {
        let mut persona = PstnPersona::empty_default();
        persona.self_name = "王先生".to_string();
        let line = build_fallback_opening_line("张师傅", "快递直接放门口。", &persona);
        assert!(line.contains("张师傅"));
        assert!(line.contains("我是王先生"));
        assert!(line.contains("快递直接放门口"));
        assert!(!line.contains("语音助手"));
        assert!(!line.contains("AI"));
    }

    #[test]
    fn sanitize_opening_strips_quotes_and_rejects_control_tags() {
        assert_eq!(
            sanitize_opening_line("“喂张师傅你好，快递麻烦放门口就行。”").as_deref(),
            Some("喂张师傅你好，快递麻烦放门口就行。")
        );
        assert_eq!(
            sanitize_opening_line("开场白：喂你好，我想订个位置").as_deref(),
            Some("喂你好，我想订个位置")
        );
        assert!(sanitize_opening_line("再见[END_CALL]").is_none());
        assert!(sanitize_opening_line("喂").is_none());
    }

    #[test]
    fn assemble_includes_all_four_layers_cleanly() {
        let mut persona = PstnPersona::empty_default();
        persona.self_name = "小王".to_string();
        persona.speaking_style = "随和简洁".to_string();
        persona.background = "住润园3栋2单元".to_string();

        let prompt = assemble_pstn_system_prompt(
            Some(DEFAULT_PSTN_OUTBOUND_PROMPT),
            Some(DEFAULT_PSTN_PROTOCOL_PROMPT),
            &persona,
            "张师傅",
            "13800138000",
            "快递放门口",
            "没人在家别按门铃",
            "喂张师傅你好，快递放门口就行。",
            Some(("顺丰快递员", "默认放鞋柜")),
        );
        assert!(prompt.contains("[我的分身档案]"));
        assert!(prompt.contains("我的自称：小王"));
        assert!(prompt.contains("住润园3栋2单元"));
        assert!(prompt.contains("与对方关系：顺丰快递员"));
        assert!(prompt.contains("对方专属备注：默认放鞋柜"));
        assert!(prompt.contains("临场补充说明：没人在家别按门铃"));
        assert!(prompt.contains("[END_CALL]"));
        assert!(prompt.contains("[DTMF:0]"));

        // When admin clears L1 protocol prompt, no hidden hardcoded protocol section is injected.
        let without_protocol = assemble_pstn_system_prompt(
            Some(DEFAULT_PSTN_OUTBOUND_PROMPT),
            None,
            &persona,
            "张师傅",
            "13800138000",
            "快递放门口",
            "",
            "喂张师傅你好",
            None,
        );
        assert!(!without_protocol.contains("[通话底层协议]"));
        assert!(!without_protocol.contains("[END_CALL]"));
    }
}
