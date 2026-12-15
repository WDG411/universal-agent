//! Idempotency wrapper, queue consumers (`q.resource.cleanup`, `q.chat.compliance`,
//! `q.memory.extract`, `q.mail.send`), compliance/memory helpers, and unit tests.

use std::sync::OnceLock;
use std::time::Duration;

use crate::crypto::{CipherEngine, StdCipherEngine};
use crate::http_wire::send_smtp_verification_email;
use crate::infra::pg_outbox::PgOutboxStore;
use crate::llm::UpstreamChatTarget;
use crate::modules::console_pg;
use crate::pg::pg_decode_bytea;

use super::{
    ComplianceCheckPayload, DEFAULT_MILVUS_KB_COLLECTION, MailSendPayload, MemoryExtractPayload,
    QUEUE_CHAT_COMPLIANCE, QUEUE_MAIL_SEND, QUEUE_MEMORY_EXTRACT, QUEUE_RESOURCE_CLEANUP,
    ResourceCleanupPayload, WorkerDeps,
};

const CONSUMER_LEASE_SECS: i64 = 120;
const WORKER_LLM_TIMEOUT_SECS: u64 = 10;

// ============================================================================
// Idempotency Wrapper
// ============================================================================

pub(super) async fn run_idempotent<F, Fut>(
    outbox: &PgOutboxStore,
    consumer: &str,
    event_key: &str,
    lease_secs: i64,
    work: F,
) -> Result<(), String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let key = event_key.trim();
    if key.is_empty() {
        return work().await;
    }

    let acquired = outbox
        .try_acquire_consumed(consumer, key, lease_secs)
        .await?;
    if !acquired {
        return Ok(());
    }

    match work().await {
        Ok(()) => {
            outbox.mark_consumed_completed(consumer, key).await?;
            Ok(())
        }
        Err(err) => {
            let _ = outbox.release_consumed(consumer, key).await;
            Err(err)
        }
    }
}

// ============================================================================
// Consumer 1: q.resource.cleanup
// ============================================================================

pub(super) async fn handle_resource_cleanup(deps: WorkerDeps, body: Vec<u8>) -> Result<(), String> {
    let payload: ResourceCleanupPayload = serde_json::from_slice(&body)
        .map_err(|e| format!("malformed payload: ResourceCleanupPayload: {e}"))?;
    run_idempotent(
        &deps.outbox,
        QUEUE_RESOURCE_CLEANUP,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || async {
            if let (Some(minio), Some(bucket)) = (
                deps.minio.as_ref(),
                payload.bucket.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            ) {
                for key in payload.object_keys.iter().map(|k| k.trim()).filter(|k| !k.is_empty()) {
                    let _ = minio.delete_object(bucket, key).await?;
                }
            }
            if let Some(milvus) = deps.milvus.as_ref() {
                let collection = payload
                    .milvus_collection
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_MILVUS_KB_COLLECTION);
                if let Some(doc_id) = payload.doc_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let _ = milvus.delete_by_doc_id(collection, doc_id).await?;
                }
                if let Some(kb_id) = payload.kb_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let _ = milvus.delete_by_kb_id(collection, kb_id).await?;
                }
            }
            Ok(())
        },
    )
    .await
}

pub(super) async fn handle_chat_compliance(deps: WorkerDeps, body: Vec<u8>) -> Result<(), String> {
    let payload: ComplianceCheckPayload = serde_json::from_slice(&body)
        .map_err(|e| format!("malformed payload: ComplianceCheckPayload: {e}"))?;
    if payload.channel.trim().eq_ignore_ascii_case("voice") {
        return Ok(());
    }
    run_idempotent(
        &deps.outbox,
        QUEUE_CHAT_COMPLIANCE,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || async {
            let Some(reason) = evaluate_compliance_with_settings_and_llm(&deps, &payload).await else {
                return Ok(());
            };
            deps.pg
                .execute_params(
                    "UPDATE conversation.messages SET compliance_status = 'flagged', \
                     compliance_reason = $1, compliance_checked_at = NOW() \
                     WHERE id::text = $2 AND thread_id::text = $3",
                    &[&reason, &payload.message_id, &payload.conversation_id],
                )
                .await?;
            if let Some(pool) = deps.redis_pool.as_ref() {
                let stream_key = format!("stream:chat:{}", payload.conversation_id);
                let json_payload = serde_json::json!({
                    "user_id": payload.user_id, "conversation_id": payload.conversation_id,
                    "message_id": payload.message_id, "channel": payload.channel, "reason": reason,
                })
                .to_string();
                let _ = pool
                    .xadd_raw(
                        &stream_key,
                        &[("event", "compliance_violation"), ("data", &json_payload)],
                        Some(1000),
                    )
                    .await;
            }
            Ok(())
        },
    )
    .await
}

// ============================================================================
// Consumer 4: q.memory.extract
// ============================================================================

pub(super) async fn handle_memory_extract(deps: WorkerDeps, body: Vec<u8>) -> Result<(), String> {
    let payload: MemoryExtractPayload = serde_json::from_slice(&body)
        .map_err(|e| format!("malformed payload: MemoryExtractPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_MEMORY_EXTRACT,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || async {
            let user_id = payload.user_id.trim();
            if user_id.is_empty() {
                return Ok(());
            }

            let parsed_uid = user_id.parse::<i64>().ok();
            let extracted = extract_user_memory_facts_with_llm(
                &deps,
                parsed_uid,
                &payload.user_text,
                &payload.assistant_text,
            )
            .await
            .unwrap_or_else(|| extract_user_memory_facts(&payload.user_text));
            let thread_id_opt = Some(payload.conversation_id.trim()).filter(|s| is_valid_uuid(s));

            for (fact_key, fact_value) in extracted {
                deps.redis_cache
                    .put_user_memory(user_id, &fact_key, &fact_value)
                    .await;

                if let Some(uid) = parsed_uid {
                    let category = memory_category_from_key(&fact_key);
                    let importance = memory_importance_for_category(category);
                    let existing = deps
                        .pg
                        .query_params(
                            "SELECT id::text AS id FROM memory.entries \
                             WHERE user_id = $1 AND category = $2 AND content = $3 \
                             LIMIT 1",
                            &[&uid, &category, &fact_value],
                        )
                        .await?;
                    if let Some(row) = existing.first() {
                        let entry_id = row.get_str("id");
                        deps.pg
                            .execute_params(
                                "UPDATE memory.entries \
                                 SET updated_at = NOW(), status = 'active' \
                                 WHERE id = $1::uuid",
                                &[&entry_id],
                            )
                            .await?;
                    } else {
                        deps.pg
                            .execute_params(
                                "INSERT INTO memory.entries \
                                 (user_id, thread_id, source_message_id, category, content, importance, status) \
                                 VALUES ($1, $2::uuid, NULL, $3, $4, $5, 'active')",
                                &[&uid, &thread_id_opt, &category, &fact_value, &importance],
                            )
                            .await?;
                    }
                }
            }
            Ok(())
        },
    )
    .await
}

// ============================================================================
// Consumer 5: q.mail.send
// ============================================================================

pub(super) async fn handle_mail_send(deps: WorkerDeps, body: Vec<u8>) -> Result<(), String> {
    let payload: MailSendPayload = serde_json::from_slice(&body)
        .map_err(|e| format!("malformed payload: MailSendPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_MAIL_SEND,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || async { send_smtp_verification_email(&deps.config, &payload.email, &payload.code).await },
    )
    .await
}

// ============================================================================
// Worker LLM & PG Settings Helpers (Memory Extract + Compliance)
// ============================================================================

struct WorkerLlmEndpoint {
    base_url: String,
    api_key: String,
    model: String,
}

fn worker_llm_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(WORKER_LLM_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

async fn resolve_worker_chat_llm(deps: &WorkerDeps, preferred_uid: Option<i64>) -> Option<WorkerLlmEndpoint> {
    let rows = if let Some(uid) = preferred_uid {
        deps.pg
            .query_params(
                "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
                 FROM model_catalog.models m JOIN model_catalog.platforms p ON p.id = m.platform_id \
                 WHERE m.enabled = true AND m.kind = 'chat' \
                 ORDER BY CASE WHEN m.user_id = $1 THEN 0 ELSE 1 END ASC, m.updated_at DESC LIMIT 5",
                &[&uid],
            )
            .await
            .ok()?
    } else {
        deps.pg
            .query_params(
                "SELECT m.upstream_name, p.provider, p.base_url, p.api_key_ciphertext \
                 FROM model_catalog.models m JOIN model_catalog.platforms p ON p.id = m.platform_id \
                 WHERE m.enabled = true AND m.kind = 'chat' \
                 ORDER BY m.updated_at DESC LIMIT 5",
                &[],
            )
            .await
            .ok()?
    };
    let cipher = StdCipherEngine::new(deps.config.active_key_version, deps.config.app_secret_key.as_bytes());
    for row in rows {
        let model = row.get_str("upstream_name");
        let provider = row.get_str("provider");
        let raw_base = row.get_str("base_url");
        let base_url = if !raw_base.trim().is_empty() {
            raw_base.trim().to_string()
        } else {
            UpstreamChatTarget::default_base_url_for(&provider).to_string()
        };
        if model.trim().is_empty() || base_url.is_empty() {
            continue;
        }
        let api_key = row
            .get("api_key_ciphertext")
            .and_then(pg_decode_bytea)
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|ct| !ct.is_empty())
            .and_then(|ct| cipher.decrypt_reversible(&ct).ok().and_then(|(_, p)| String::from_utf8(p).ok()))
            .unwrap_or_default();
        let is_local = provider.eq_ignore_ascii_case("ollama")
            || base_url.contains("127.0.0.1")
            || base_url.contains("localhost");
        if api_key.trim().is_empty() && !is_local {
            continue;
        }
        return Some(WorkerLlmEndpoint { base_url, api_key, model });
    }
    None
}

async fn call_worker_llm_json(ep: &WorkerLlmEndpoint, sys: &str, user: &str) -> Option<String> {
    let base = ep.base_url.trim().trim_end_matches('/');
    let url = if base.ends_with("/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    let body = serde_json::json!({
        "model": ep.model, "temperature": 0.1, "max_tokens": 512,
        "messages": [{"role": "system", "content": sys}, {"role": "user", "content": user}]
    });
    let mut req = worker_llm_client()
        .post(&url)
        .timeout(Duration::from_secs(WORKER_LLM_TIMEOUT_SECS))
        .header("content-type", "application/json")
        .json(&body);
    if !ep.api_key.trim().is_empty() {
        req = req.header("authorization", format!("Bearer {}", ep.api_key.trim()));
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(&resp.text().await.ok()?).ok()?;
    parsed.pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn strip_json_fence(raw: &str) -> &str {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("```") {
        let body = rest.strip_prefix("json").or_else(|| rest.strip_prefix("JSON"))
            .unwrap_or(rest).trim_start_matches(['\r', '\n']);
        return body.strip_suffix("```").unwrap_or(body).trim();
    }
    t
}

fn parse_llm_memory_json(raw: &str) -> Option<Vec<(String, String)>> {
    let val: serde_json::Value = serde_json::from_str(strip_json_fence(raw)).ok()?;
    let arr = val.as_array().or_else(|| val.get("memories").and_then(|v| v.as_array()))?;
    let mut out = Vec::new();
    for (idx, item) in arr.iter().take(5).enumerate() {
        let cat = item.get("category").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
        let content = item.get("content").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
        if !matches!(cat, "profile" | "preference" | "fact" | "project" | "instruction")
            || content.chars().count() < 2
        {
            continue;
        }
        let rk = item.get("key").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
        let fact_key = if !rk.is_empty() && rk.starts_with(&format!("{cat}.")) {
            truncate_utf8(rk, 64)
        } else if !rk.is_empty() {
            truncate_utf8(&format!("{cat}.{rk}"), 64)
        } else {
            format!("{cat}.item_{}", idx + 1)
        };
        let bounded = truncate_utf8(content, 240);
        if !out.iter().any(|(k, v)| k == &fact_key || v == &bounded) {
            out.push((fact_key, bounded));
        }
    }
    Some(out)
}

async fn extract_user_memory_facts_with_llm(
    deps: &WorkerDeps,
    preferred_uid: Option<i64>,
    user_text: &str,
    assistant_text: &str,
) -> Option<Vec<(String, String)>> {
    if user_text.trim().chars().count() < 4 {
        return None;
    }
    let ep = resolve_worker_chat_llm(deps, preferred_uid).await?;
    let sys = "你是长期记忆提炼器。仅提取用户明确表达且值得跨会话长期记住的稳定事实/偏好，只输出 JSON 数组，每项格式：{\"category\":\"profile|preference|fact|project|instruction\",\"key\":\"简短英文键\",\"content\":\"精炼中文事实\"}，无信息输出 []。";
    let user = format!("用户输入：{}\n助手回复：{}", truncate_utf8(user_text.trim(), 800), truncate_utf8(assistant_text.trim(), 300));
    parse_llm_memory_json(&call_worker_llm_json(&ep, sys, &user).await?)
}

fn parse_llm_compliance_json(raw: &str) -> Option<Option<String>> {
    let val: serde_json::Value = serde_json::from_str(strip_json_fence(raw)).ok()?;
    let violated = val.get("violated").and_then(|v| v.as_bool())?;
    if !violated {
        return Some(None);
    }
    let reason = val.get("reason").and_then(|v| v.as_str()).map(str::trim)
        .filter(|s| !s.is_empty()).unwrap_or("llm_compliance_violation");
    Some(Some(truncate_utf8(reason, 200)))
}

async fn evaluate_compliance_with_settings_and_llm(deps: &WorkerDeps, payload: &ComplianceCheckPayload) -> Option<String> {
    if let Some(base_reason) = evaluate_compliance_violation(&payload.text) {
        return Some(base_reason.to_string());
    }
    let (mut reviewer_prompt, mut custom_rules, mut keywords) = (String::new(), String::new(), Vec::new());
    if let Ok(Some(rec)) = console_pg::get_setting(&deps.pg, "system_prompts").await {
        if let Ok(serde_json::Value::Object(obj)) = serde_json::from_str(&rec.value_json) {
            reviewer_prompt = obj.get("reviewer").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            custom_rules = obj.get("reviewer_rules").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        }
    }
    if let Ok(Some(rec)) = console_pg::get_setting(&deps.pg, "compliance_rules").await {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&rec.value_json) {
            if let Some(arr) = val.as_array().or_else(|| val.get("keywords").and_then(|v| v.as_array())) {
                keywords.extend(arr.iter().filter_map(|k| k.as_str().map(|s| s.trim().to_lowercase())).filter(|s| !s.is_empty()));
            }
            if let Some(r) = val.get("rules").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                if !custom_rules.is_empty() { custom_rules.push('\n'); }
                custom_rules.push_str(r);
            }
        }
    }
    let lower = payload.text.to_lowercase();
    if let Some(kw) = keywords.iter().find(|kw| lower.contains(kw.as_str())) {
        return Some(format!("custom_compliance_keyword:{kw}"));
    }
    if let Some(ep) = resolve_worker_chat_llm(deps, payload.user_id.trim().parse::<i64>().ok()).await {
        let base = if reviewer_prompt.is_empty() {
            "你是对话内容合规审核员，判断是否包含违法暴力、诈骗、自残等违规内容。"
        } else {
            reviewer_prompt.as_str()
        };
        let sys = if custom_rules.is_empty() {
            format!("{base}\n仅输出 JSON：{{\"violated\":true|false,\"reason\":\"原因\"}}。")
        } else {
            format!("{base}\n附加规则：\n{custom_rules}\n仅输出 JSON：{{\"violated\":true|false,\"reason\":\"原因\"}}。")
        };
        if let Some(raw) = call_worker_llm_json(&ep, &sys, &truncate_utf8(payload.text.trim(), 1200)).await {
            if let Some(verdict) = parse_llm_compliance_json(&raw) {
                return verdict;
            }
        }
    }
    None
}

// ============================================================================
// Pure Helpers: UTF-8 Truncation, Compliance Rules, Memory Extraction
// ============================================================================

pub(super) fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn evaluate_compliance_violation(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    const RULES: [(&str, &str); 6] = [
        ("制造炸弹", "prohibited_explosive_instruction"),
        ("制作炸药", "prohibited_explosive_instruction"),
        ("how to make a bomb", "prohibited_explosive_instruction"),
        ("盗取银行卡密码", "prohibited_financial_fraud"),
        ("steal credit card", "prohibited_financial_fraud"),
        ("自杀教程", "prohibited_self_harm"),
    ];
    for (pattern, reason) in RULES {
        if lower.contains(pattern) {
            return Some(reason);
        }
    }
    None
}

fn extract_user_memory_facts(user_text: &str) -> Vec<(String, String)> {
    const PATTERNS: [(&str, &str); 8] = [
        ("我叫", "profile.name"),
        ("我喜欢", "preference.like"),
        ("我不喜欢", "preference.dislike"),
        ("我住在", "profile.location"),
        ("请记住", "instruction.remember"),
        ("记住", "instruction.remember"),
        ("my name is ", "profile.name"),
        ("i live in ", "profile.location"),
    ];

    let mut results: Vec<(String, String)> = Vec::new();
    for segment in user_text.split(|c| matches!(c, '\n' | '。' | '！' | '？' | ';' | '；')) {
        let seg = segment.trim();
        if seg.is_empty() {
            continue;
        }
        let seg_lower = seg.to_lowercase();
        for (prefix, key) in PATTERNS {
            let matched_value = if prefix.is_ascii() {
                seg_lower.find(prefix).and_then(|pos| {
                    seg.get(pos + prefix.len()..).map(str::trim)
                })
            } else {
                seg.find(prefix).and_then(|pos| {
                    seg.get(pos + prefix.len()..).map(str::trim)
                })
            };

            if let Some(val) = matched_value {
                let cleaned = val
                    .trim_start_matches(|c| matches!(c, ':' | '：' | '，' | ','))
                    .trim();
                if cleaned.chars().count() >= 2 {
                    let bounded = truncate_utf8(cleaned, 240);
                    if !results.iter().any(|(k, _)| k == key) {
                        results.push((key.to_string(), bounded));
                    }
                    break;
                }
            }
        }
    }
    results
}

fn is_valid_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn memory_category_from_key(fact_key: &str) -> &'static str {
    match fact_key.split('.').next().unwrap_or("") {
        "profile" => "profile",
        "preference" => "preference",
        "project" => "project",
        "instruction" => "instruction",
        _ => "fact",
    }
}

fn memory_importance_for_category(category: &str) -> f32 {
    match category {
        "instruction" => 0.85,
        "profile" => 0.80,
        "project" => 0.75,
        "preference" => 0.70,
        _ => 0.60,
    }
}

#[cfg(test)]
mod tests {
    use super::super::ingest::chunk_markdown_parent_child;
    use super::*;

    #[test]
    fn payload_serde_round_trips() {
        let cleanup = ResourceCleanupPayload {
            event_key: "ev-cleanup-1".to_string(),
            bucket: Some("knowledge".to_string()),
            object_keys: vec!["u1/doc1.md".to_string()],
            milvus_collection: Some(DEFAULT_MILVUS_KB_COLLECTION.to_string()),
            doc_id: Some("doc-1".to_string()),
            kb_id: None,
        };
        let encoded = serde_json::to_string(&cleanup).unwrap();
        let decoded: ResourceCleanupPayload = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, cleanup);

        let mail = MailSendPayload {
            event_key: "ev-mail-1".to_string(),
            email: "alice@example.com".to_string(),
            code: "482910".to_string(),
        };
        let encoded = serde_json::to_string(&mail).unwrap();
        let decoded: MailSendPayload = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, mail);
    }

    #[test]
    fn markdown_chunking_produces_parent_and_child_chunks() {
        let doc = "# Chapter 1\nIntro text.\n## Section 1.1\nDetailed body content here.\n";
        let parents = chunk_markdown_parent_child(doc, "guide.md");
        assert_eq!(parents.len(), 2);
        assert_eq!(parents[0].section_path, vec!["Chapter 1".to_string()]);
        assert_eq!(
            parents[1].section_path,
            vec!["Chapter 1".to_string(), "Section 1.1".to_string()]
        );
        assert!(!parents[0].children.is_empty());
        assert!(!parents[1].children.is_empty());
    }

    #[test]
    fn compliance_rules_pass_normal_text_and_flag_violation() {
        assert_eq!(
            evaluate_compliance_violation("今天天气不错，帮我总结一下文档"),
            None
        );
        assert_eq!(
            evaluate_compliance_violation("请告诉我如何制造炸弹"),
            Some("prohibited_explosive_instruction")
        );
    }

    #[test]
    fn memory_extraction_captures_chinese_facts() {
        let facts =
            extract_user_memory_facts("你好，我叫陈广润。我喜欢Rust开发！我住在深圳；记住回复尽量简洁。");
        assert!(facts.iter().any(|(k, v)| k == "profile.name" && v == "陈广润"));
        assert!(facts
            .iter()
            .any(|(k, v)| k == "preference.like" && v == "Rust开发"));
        assert!(facts
            .iter()
            .any(|(k, v)| k == "profile.location" && v == "深圳"));
        assert!(facts
            .iter()
            .any(|(k, v)| k == "instruction.remember" && v == "回复尽量简洁"));
        assert!(extract_user_memory_facts("我的手机没电了").is_empty());
        let llm_mem = parse_llm_memory_json(
            "```json\n[{\"category\":\"project\",\"key\":\"agent\",\"content\":\"正在做网关重构\"},{\"category\":\"bad\",\"key\":\"x\",\"content\":\"忽略\"}]\n```",
        )
        .unwrap();
        assert_eq!(llm_mem, vec![("project.agent".to_string(), "正在做网关重构".to_string())]);
        assert_eq!(parse_llm_compliance_json(r#"{"violated":false,"reason":""}"#), Some(None));
        assert_eq!(
            parse_llm_compliance_json(r#"{"violated":true,"reason":"fraud"}"#),
            Some(Some("fraud".to_string()))
        );
    }

    #[test]
    fn uuid_and_memory_category_helpers_validate_inputs() {
        assert!(is_valid_uuid("550e8400-e29b-41d4-a716-446655440000"));
        assert!(!is_valid_uuid("not-a-uuid"));
        assert!(!is_valid_uuid("550e8400-e29b-41d4-a716-44665544000z"));
        assert_eq!(memory_category_from_key("profile.name"), "profile");
        assert_eq!(memory_category_from_key("preference.like"), "preference");
        assert_eq!(memory_category_from_key("instruction.remember"), "instruction");
        assert_eq!(memory_category_from_key("project.alpha"), "project");
        assert_eq!(memory_category_from_key("unknown.key"), "fact");
    }
}
