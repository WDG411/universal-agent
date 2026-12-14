//! Idempotency wrapper, queue consumers (`q.resource.cleanup`, `q.chat.compliance`,
//! `q.memory.extract`, `q.mail.send`), compliance/memory helpers, and unit tests.

use crate::http_wire::send_smtp_verification_email;
use crate::infra::pg_outbox::PgOutboxStore;
use crate::pg::pg_quote;

use super::{
    ComplianceCheckPayload, DEFAULT_MILVUS_KB_COLLECTION, MailSendPayload, MemoryExtractPayload,
    QUEUE_CHAT_COMPLIANCE, QUEUE_MAIL_SEND, QUEUE_MEMORY_EXTRACT, QUEUE_RESOURCE_CLEANUP,
    ResourceCleanupPayload, WorkerDeps,
};

const CONSUMER_LEASE_SECS: i64 = 120;

// ============================================================================
// Idempotency Wrapper
// ============================================================================

pub(super) fn run_idempotent<F>(
    outbox: &PgOutboxStore,
    consumer: &str,
    event_key: &str,
    lease_secs: i64,
    work: F,
) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
    let key = event_key.trim();
    if key.is_empty() {
        return work();
    }

    let acquired = outbox.try_acquire_consumed(consumer, key, lease_secs)?;
    if !acquired {
        return Ok(());
    }

    match work() {
        Ok(()) => {
            outbox.mark_consumed_completed(consumer, key)?;
            Ok(())
        }
        Err(err) => {
            let _ = outbox.release_consumed(consumer, key);
            Err(err)
        }
    }
}

// ============================================================================
// Consumer 1: q.resource.cleanup
// ============================================================================

pub(super) fn handle_resource_cleanup(deps: &WorkerDeps, body: &[u8]) -> Result<(), String> {
    let payload: ResourceCleanupPayload = serde_json::from_slice(body)
        .map_err(|e| format!("malformed payload: ResourceCleanupPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_RESOURCE_CLEANUP,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || {
            if let (Some(minio), Some(bucket)) = (
                deps.minio.as_ref(),
                payload.bucket.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            ) {
                for key in &payload.object_keys {
                    let trimmed = key.trim();
                    if !trimmed.is_empty() {
                        let _ = minio.delete_object(bucket, trimmed)?;
                    }
                }
            }

            if let Some(milvus) = deps.milvus.as_ref() {
                let collection = payload
                    .milvus_collection
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_MILVUS_KB_COLLECTION);

                if let Some(doc_id) = payload
                    .doc_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let _ = milvus.delete_by_doc_id(collection, doc_id)?;
                }

                if let Some(kb_id) = payload
                    .kb_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let _ = milvus.delete_by_kb_id(collection, kb_id)?;
                }
            }

            Ok(())
        },
    )
}

// ============================================================================
// Consumer 3: q.chat.compliance
// ============================================================================

pub(super) fn handle_chat_compliance(deps: &WorkerDeps, body: &[u8]) -> Result<(), String> {
    let payload: ComplianceCheckPayload = serde_json::from_slice(body)
        .map_err(|e| format!("malformed payload: ComplianceCheckPayload: {e}"))?;

    // Voice channel skips async text compliance per architecture contract.
    if payload.channel.trim().eq_ignore_ascii_case("voice") {
        return Ok(());
    }

    run_idempotent(
        &deps.outbox,
        QUEUE_CHAT_COMPLIANCE,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || {
            // Zero DB writes on pass; only persist & notify on violation.
            let Some(reason) = evaluate_compliance_violation(&payload.text) else {
                return Ok(());
            };

            let update_sql = format!(
                "UPDATE conversation.messages \
                 SET compliance_status = 'flagged', \
                     compliance_reason = {}, \
                     compliance_checked_at = NOW() \
                 WHERE id::text = {} AND thread_id::text = {}",
                pg_quote(reason),
                pg_quote(&payload.message_id),
                pg_quote(&payload.conversation_id),
            );
            deps.pg.execute(&update_sql)?;

            if let Some(pool) = deps.redis_pool.as_ref() {
                let fields: [(&str, &str); 6] = [
                    ("event", "compliance_violation"),
                    ("user_id", &payload.user_id),
                    ("conversation_id", &payload.conversation_id),
                    ("message_id", &payload.message_id),
                    ("channel", &payload.channel),
                    ("reason", reason),
                ];
                let _ = pool.xadd_raw("compliance_violation", &fields, Some(1000));
            }

            Ok(())
        },
    )
}

// ============================================================================
// Consumer 4: q.memory.extract
// ============================================================================

pub(super) fn handle_memory_extract(deps: &WorkerDeps, body: &[u8]) -> Result<(), String> {
    let payload: MemoryExtractPayload = serde_json::from_slice(body)
        .map_err(|e| format!("malformed payload: MemoryExtractPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_MEMORY_EXTRACT,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || {
            let user_id = payload.user_id.trim();
            if user_id.is_empty() {
                return Ok(());
            }

            let extracted = extract_user_memory_facts(&payload.user_text);
            for (fact_key, fact_value) in extracted {
                deps.redis_cache
                    .put_user_memory(user_id, &fact_key, &fact_value);
            }
            Ok(())
        },
    )
}

// ============================================================================
// Consumer 5: q.mail.send
// ============================================================================

pub(super) fn handle_mail_send(deps: &WorkerDeps, body: &[u8]) -> Result<(), String> {
    let payload: MailSendPayload = serde_json::from_slice(body)
        .map_err(|e| format!("malformed payload: MailSendPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_MAIL_SEND,
        &payload.event_key,
        CONSUMER_LEASE_SECS,
        || send_smtp_verification_email(&deps.config, &payload.email, &payload.code),
    )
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
    const PATTERNS: [(&str, &str); 9] = [
        ("我叫", "profile.name"),
        ("我喜欢", "preference.like"),
        ("我不喜欢", "preference.dislike"),
        ("我住在", "profile.location"),
        ("我的", "profile.detail"),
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
    }
}
