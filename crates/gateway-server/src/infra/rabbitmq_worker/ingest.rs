//! Consumer 2 (`q.knowledge.ingest`) and Markdown parent-child chunking helpers.

use std::time::Duration;

use crate::crypto::StdCipherEngine;
use crate::http::GatewayApp;
use crate::infra::milvus_v2::MilvusChunkRecord;
use crate::infra::redis_pool::RedisPool;
use crate::modules::knowledge_pg;
use crate::pg::{pg_quote, PgClient};

use super::consumers::{run_idempotent, truncate_utf8};
use super::{
    DEFAULT_MILVUS_KB_COLLECTION, KnowledgeIngestPayload, QUEUE_KNOWLEDGE_INGEST, WorkerDeps,
};

const INGEST_LEASE_SECS: i64 = 300;
const MILVUS_UPSERT_BATCH_SIZE: usize = 64;
const MAX_MILVUS_CHUNK_BYTES: usize = 4000;
const MINERU_TIMEOUT_SECS: u64 = 120;

// ============================================================================
// Consumer 2: q.knowledge.ingest
// ============================================================================

pub(super) fn handle_knowledge_ingest(deps: &WorkerDeps, body: &[u8]) -> Result<(), String> {
    let payload: KnowledgeIngestPayload = serde_json::from_slice(body)
        .map_err(|e| format!("malformed payload: KnowledgeIngestPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_KNOWLEDGE_INGEST,
        &payload.event_key,
        INGEST_LEASE_SECS,
        || {
            if let Err(err) = execute_knowledge_ingest(deps, &payload) {
                let _ = mark_document_ingest_failed(&deps.pg, &payload, &err);
                push_knowledge_stream_event(
                    deps.redis_pool.as_ref(),
                    &payload,
                    "failed",
                    0,
                    0,
                    Some(&err),
                );
                return Err(err);
            }
            Ok(())
        },
    )
}

fn execute_knowledge_ingest(
    deps: &WorkerDeps,
    payload: &KnowledgeIngestPayload,
) -> Result<(), String> {
    let q_doc = pg_quote(&payload.doc_id);
    // `knowledge.documents.status` CHECK allows ('uploaded','processing','ready','failed');
    // `knowledge.ingestion_jobs.status` CHECK allows ('queued','parsing','indexing','succeeded','failed').
    let start_sql = format!(
        "UPDATE knowledge.documents \
         SET status = 'processing', parent_chunks = 0, child_chunks = 0 \
         WHERE id::text = {q_doc} AND user_id = {}; \
         UPDATE knowledge.ingestion_jobs \
         SET status = 'indexing', started_at = COALESCE(started_at, NOW()) \
         WHERE doc_id::text = {q_doc} AND user_id = {} AND status IN ('queued', 'parsing', 'indexing')",
        payload.user_id, payload.user_id,
    );
    deps.pg.execute(&start_sql)?;
    push_knowledge_stream_event(
        deps.redis_pool.as_ref(),
        payload,
        "indexing",
        0,
        0,
        None,
    );

    let minio = deps
        .minio
        .as_ref()
        .ok_or_else(|| "minio client unavailable for knowledge ingest".to_string())?;
    let raw_bytes = minio.get_object(&payload.bucket, &payload.object_key)?;
    let mineru_token = resolve_mineru_token(deps, payload.user_id);
    let extracted_text = extract_document_text_with_token(
        &raw_bytes,
        &payload.file_name,
        &payload.mime_type,
        mineru_token.as_deref(),
    )?;
    let parent_chunks = chunk_markdown_parent_child(&extracted_text, &payload.file_name);

    // Replace existing parent chunks for idempotent re-ingestion.
    let delete_parents_sql = format!(
        "DELETE FROM knowledge.parent_chunks WHERE doc_id = {q_doc}::uuid"
    );
    deps.pg.execute(&delete_parents_sql)?;

    let mut pending_chunks: Vec<(String, String, String)> = Vec::new();
    let mut global_child_idx: usize = 0;

    for (p_idx, parent) in parent_chunks.iter().enumerate() {
        let section_array_sql = format_pg_text_array(&parent.section_path);
        let insert_parent_sql = format!(
            "INSERT INTO knowledge.parent_chunks (doc_id, chunk_index, section_path, content) \
             VALUES ({q_doc}::uuid, {}, {}, {}) \
             RETURNING id::text AS id",
            p_idx as i32,
            section_array_sql,
            pg_quote(&parent.content),
        );
        let rows = deps.pg.query(&insert_parent_sql)?;
        let parent_id = rows
            .first()
            .map(|r| r.get_str("id"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}:p{}", payload.doc_id, p_idx));

        for child_text in &parent.children {
            let chunk_text = truncate_utf8(child_text, MAX_MILVUS_CHUNK_BYTES);
            let chunk_id = truncate_utf8(&format!("{}:{}", payload.doc_id, global_child_idx), 128);
            pending_chunks.push((chunk_id, parent_id.clone(), chunk_text));
            global_child_idx += 1;
        }
    }

    let chunk_texts: Vec<String> = pending_chunks.iter().map(|(_, _, t)| t.clone()).collect();
    let (vectors, vector_dim) = GatewayApp::embed_texts_real(
        Some(&deps.pg),
        &payload.embedding_model,
        &chunk_texts,
    )
    .map_err(|e| format!("知识库向量化失败: {e}"))?;

    let milvus_records: Vec<MilvusChunkRecord> = pending_chunks
        .into_iter()
        .zip(vectors)
        .map(|((id, parent_id, chunk_text), dense_vector)| MilvusChunkRecord {
            id,
            user_id: payload.user_id,
            kb_id: payload.kb_id.clone(),
            doc_id: payload.doc_id.clone(),
            parent_id,
            chunk_text,
            dense_vector,
        })
        .collect();

    if let Some(milvus) = deps.milvus.as_ref() {
        milvus.ensure_collection(DEFAULT_MILVUS_KB_COLLECTION, vector_dim)?;
        let _ = milvus.delete_by_doc_id(DEFAULT_MILVUS_KB_COLLECTION, &payload.doc_id);
        for batch in milvus_records.chunks(MILVUS_UPSERT_BATCH_SIZE) {
            let _ = milvus.upsert_chunks(DEFAULT_MILVUS_KB_COLLECTION, batch)?;
        }
    }

    let parent_count = parent_chunks.len().max(1) as i32;
    let child_count = milvus_records.len().max(1) as i32;
    let ready_sql = format!(
        "UPDATE knowledge.documents \
         SET status = 'ready', parent_chunks = {parent_count}, child_chunks = {child_count} \
         WHERE id::text = {q_doc} AND user_id = {}; \
         UPDATE knowledge.ingestion_jobs \
         SET status = 'succeeded', lease_token = NULL, lease_until = NULL, \
             error_message = NULL, finished_at = NOW() \
         WHERE doc_id::text = {q_doc} AND user_id = {} AND status IN ('queued', 'parsing', 'indexing')",
        payload.user_id, payload.user_id,
    );
    deps.pg.execute(&ready_sql)?;

    push_knowledge_stream_event(
        deps.redis_pool.as_ref(),
        payload,
        "ready",
        parent_count,
        child_count,
        None,
    );

    Ok(())
}

fn mark_document_ingest_failed(
    pg: &PgClient,
    payload: &KnowledgeIngestPayload,
    error: &str,
) -> Result<(), String> {
    let q_doc = pg_quote(&payload.doc_id);
    let err_trimmed = truncate_utf8(error, 950);
    let fail_sql = format!(
        "UPDATE knowledge.documents \
         SET status = 'failed', parent_chunks = 0, child_chunks = 0 \
         WHERE id::text = {q_doc} AND user_id = {}; \
         UPDATE knowledge.ingestion_jobs \
         SET status = 'failed', lease_token = NULL, lease_until = NULL, \
             error_message = {}, finished_at = NOW() \
         WHERE doc_id::text = {q_doc} AND user_id = {} AND status IN ('queued', 'parsing', 'indexing')",
        payload.user_id,
        pg_quote(&err_trimmed),
        payload.user_id,
    );
    pg.execute(&fail_sql)
}

fn push_knowledge_stream_event(
    redis_pool: Option<&RedisPool>,
    payload: &KnowledgeIngestPayload,
    status: &str,
    parent_chunks: i32,
    child_chunks: i32,
    error: Option<&str>,
) {
    let Some(pool) = redis_pool else {
        return;
    };
    let stream_key = format!("stream:knowledge:{}", payload.user_id);
    let json_payload = serde_json::json!({
        "kb_id": payload.kb_id,
        "doc_id": payload.doc_id,
        "file_name": payload.file_name,
        "status": status,
        "parent_chunks": parent_chunks,
        "child_chunks": child_chunks,
        "error": error,
    })
    .to_string();
    let fields: [(&str, &str); 2] = [("event", "document_status"), ("data", &json_payload)];
    let _ = pool.xadd_raw(&stream_key, &fields, Some(500));
}

// ============================================================================
// Pure Helpers: Markdown Chunking & Postgres Array Formatting
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParentChunkDraft {
    pub(super) section_path: Vec<String>,
    pub(super) content: String,
    pub(super) children: Vec<String>,
}

fn is_binary_document(bytes: &[u8], file_name: &str, mime_type: &str) -> bool {
    let is_pdf_magic = bytes.starts_with(b"%PDF-");
    let is_zip_magic = bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06");
    let is_ole_magic = bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    if is_pdf_magic || is_zip_magic || is_ole_magic {
        return true;
    }
    let name_l = file_name.trim().to_ascii_lowercase();
    let mime_l = mime_type.trim().to_ascii_lowercase();
    let ext_binary = name_l.ends_with(".pdf")
        || name_l.ends_with(".docx")
        || name_l.ends_with(".pptx")
        || name_l.ends_with(".xlsx")
        || name_l.ends_with(".doc")
        || name_l.ends_with(".ppt");
    let mime_binary = mime_l.contains("application/pdf")
        || mime_l.contains("officedocument")
        || mime_l.contains("msword")
        || mime_l.contains("ms-powerpoint");
    ext_binary || mime_binary
}

fn resolve_mineru_token(deps: &WorkerDeps, user_id: i64) -> Option<String> {
    if let Ok(settings) = knowledge_pg::get_user_settings(&deps.pg, user_id) {
        let cipher = StdCipherEngine::new(
            deps.config.active_key_version,
            deps.config.app_secret_key.as_bytes(),
        );
        match knowledge_pg::decrypt_mineru_token(&cipher, &settings) {
            Ok(Some(token)) if !token.trim().is_empty() => {
                return Some(token.trim().to_string());
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!(
                    "[knowledge-ingest] failed to decrypt user {} mineru_token: {}",
                    user_id, e
                );
            }
        }
    }
    std::env::var("MINERU_API_TOKEN")
        .ok()
        .or_else(|| std::env::var("MINERU_TOKEN").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn call_mineru_parse_api(
    mineru_url: &str,
    raw_bytes: &[u8],
    file_name: &str,
    mime_type: &str,
    mineru_token: Option<&str>,
) -> Result<String, String> {
    let boundary = "----AgentReactMinerUBoundary7f3e9a";
    let safe_file_name = if file_name.trim().is_empty() {
        "document.bin"
    } else {
        file_name.trim()
    };
    let safe_mime = if mime_type.trim().is_empty() {
        "application/octet-stream"
    } else {
        mime_type.trim()
    };

    let mut body = Vec::with_capacity(raw_bytes.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{safe_file_name}\"\r\nContent-Type: {safe_mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(raw_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(MINERU_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("failed to build MinerU HTTP client: {e}"))?;

    let mut req = client
        .post(mineru_url.trim())
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body);

    let effective_token = mineru_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("MINERU_API_TOKEN")
                .ok()
                .or_else(|| std::env::var("MINERU_TOKEN").ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    if let Some(token) = effective_token {
        req = req.header("authorization", format!("Bearer {token}"));
    }

    let resp = req
        .send()
        .map_err(|e| format!("MinerU request failed: {e}"))?;
    let status = resp.status().as_u16();
    let resp_text = resp.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(format!("MinerU returned HTTP {status}: {resp_text}"));
    }

    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&resp_text) {
        let extracted = json
            .get("md_content")
            .and_then(|v| v.as_str())
            .or_else(|| json.get("markdown").and_then(|v| v.as_str()))
            .or_else(|| json.get("content").and_then(|v| v.as_str()))
            .or_else(|| json.get("text").and_then(|v| v.as_str()))
            .or_else(|| {
                json.get("data")
                    .and_then(|d| {
                        d.get("md_content")
                            .or_else(|| d.get("markdown"))
                            .or_else(|| d.get("content"))
                    })
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("")
            .trim();
        if !extracted.is_empty() {
            return Ok(extracted.replace("\r\n", "\n"));
        }
        return Err("MinerU response contained empty markdown content".to_string());
    }

    let plain = resp_text.trim();
    if plain.is_empty() {
        return Err("MinerU returned empty body".to_string());
    }
    Ok(plain.replace("\r\n", "\n"))
}

fn extract_document_text_with_token(
    bytes: &[u8],
    file_name: &str,
    mime_type: &str,
    mineru_token: Option<&str>,
) -> Result<String, String> {
    if is_binary_document(bytes, file_name, mime_type) {
        let mineru_url = std::env::var("MINERU_API_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(url) = mineru_url {
            return call_mineru_parse_api(&url, bytes, file_name, mime_type, mineru_token);
        }
        return Err("PDF/Office 二进制解析需配置 MINERU_API_URL".to_string());
    }
    let lossy = String::from_utf8_lossy(bytes);
    Ok(lossy.replace('\0', "").replace("\r\n", "\n"))
}

#[cfg(test)]
pub(super) fn extract_document_text(
    bytes: &[u8],
    file_name: &str,
    mime_type: &str,
) -> Result<String, String> {
    extract_document_text_with_token(bytes, file_name, mime_type, None)
}

pub(super) fn chunk_markdown_parent_child(text: &str, file_name: &str) -> Vec<ParentChunkDraft> {
    const MAX_PARENT_CHARS: usize = 1600;
    const CHILD_CHUNK_CHARS: usize = 480;
    const CHILD_OVERLAP_CHARS: usize = 80;

    let mut raw_sections: Vec<(Vec<String>, String)> = Vec::new();
    let mut heading_stack: Vec<(usize, String)> = Vec::new();
    let mut current_buf = String::new();
    let mut current_path: Vec<String> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((level, title)) = parse_markdown_heading(trimmed) {
            if !current_buf.trim().is_empty() {
                raw_sections.push((current_path.clone(), current_buf.trim().to_string()));
                current_buf.clear();
            }
            while let Some((top_level, _)) = heading_stack.last() {
                if *top_level >= level {
                    heading_stack.pop();
                } else {
                    break;
                }
            }
            heading_stack.push((level, title.to_string()));
            current_path = heading_stack.iter().map(|(_, t)| t.clone()).collect();
            current_buf.push_str(trimmed);
            current_buf.push('\n');
        } else {
            current_buf.push_str(line);
            current_buf.push('\n');
            if current_buf.chars().count() >= MAX_PARENT_CHARS && trimmed.is_empty() {
                let piece = current_buf.trim().to_string();
                if !piece.is_empty() {
                    raw_sections.push((current_path.clone(), piece));
                }
                current_buf.clear();
            }
        }
    }

    if !current_buf.trim().is_empty() {
        raw_sections.push((current_path, current_buf.trim().to_string()));
    }

    if raw_sections.is_empty() {
        let fallback = if file_name.trim().is_empty() {
            "empty document".to_string()
        } else {
            file_name.trim().to_string()
        };
        raw_sections.push((Vec::new(), fallback));
    }

    let mut parents = Vec::new();
    for (section_path, section_text) in raw_sections {
        for parent_piece in split_by_char_window(&section_text, MAX_PARENT_CHARS, 0) {
            let children =
                split_by_char_window(&parent_piece, CHILD_CHUNK_CHARS, CHILD_OVERLAP_CHARS);
            let children = if children.is_empty() {
                vec![parent_piece.clone()]
            } else {
                children
            };
            parents.push(ParentChunkDraft {
                section_path: section_path.clone(),
                content: parent_piece,
                children,
            });
        }
    }

    parents
}

fn parse_markdown_heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line.get(hashes..)?;
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        None
    } else {
        Some((hashes, title))
    }
}

fn split_by_char_window(text: &str, max_chars: usize, overlap_chars: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return Vec::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        return vec![trimmed.to_string()];
    }

    let step = max_chars.saturating_sub(overlap_chars).max(1);
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let end = (start + max_chars).min(chars.len());
        let slice: String = chars[start..end].iter().collect();
        let cleaned = slice.trim();
        if !cleaned.is_empty() {
            out.push(cleaned.to_string());
        }
        if end == chars.len() {
            break;
        }
        start += step;
    }
    out
}

fn format_pg_text_array(items: &[String]) -> String {
    if items.is_empty() {
        return "ARRAY[]::text[]".to_string();
    }
    let elems: Vec<String> = items.iter().map(|s| pg_quote(s)).collect();
    format!("ARRAY[{}]::text[]", elems.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_document_text_allows_plain_markdown() {
        let md = b"# Title\r\nHello world\r\n";
        let text = extract_document_text(md, "notes.md", "text/markdown").expect("plain md");
        assert_eq!(text, "# Title\nHello world\n");
    }

    #[test]
    fn test_extract_document_text_rejects_binary_pdf_and_docx_without_mineru() {
        if std::env::var("MINERU_API_URL")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
        {
            return;
        }
        let pdf_err = extract_document_text(b"%PDF-1.7\n\xFF\xFE", "report.pdf", "application/pdf")
            .expect_err("pdf without mineru must error");
        assert!(pdf_err.contains("MINERU_API_URL"));

        let docx_err = extract_document_text(
            b"PK\x03\x04\x14\x00\x06\x00",
            "doc.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )
        .expect_err("docx without mineru must error");
        assert!(docx_err.contains("MINERU_API_URL"));
    }
}
