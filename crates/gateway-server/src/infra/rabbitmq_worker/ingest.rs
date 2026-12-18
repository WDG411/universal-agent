//! Consumer 2 (`q.knowledge.ingest`) and Markdown parent-child chunking helpers.

use std::sync::OnceLock;
use std::time::Duration;

use crate::crypto::StdCipherEngine;
use crate::http::GatewayApp;
use crate::infra::milvus_v2::MilvusChunkRecord;
use crate::infra::redis_pool::RedisPool;
use crate::modules::knowledge_pg;
use crate::pg::PgClient;

use super::consumers::{run_idempotent, truncate_utf8};
use super::{
    DEFAULT_MILVUS_KB_COLLECTION, KnowledgeChunkingParams, KnowledgeIngestPayload,
    QUEUE_KNOWLEDGE_INGEST, WorkerDeps,
};

const INGEST_LEASE_SECS: i64 = 300;
const MILVUS_UPSERT_BATCH_SIZE: usize = 64;
const MAX_MILVUS_CHUNK_BYTES: usize = 4000;
const MINERU_TIMEOUT_SECS: u64 = 120;

// ============================================================================
// Consumer 2: q.knowledge.ingest
// ============================================================================

pub(super) async fn handle_knowledge_ingest(deps: WorkerDeps, body: Vec<u8>) -> Result<(), String> {
    let payload: KnowledgeIngestPayload = serde_json::from_slice(&body)
        .map_err(|e| format!("malformed payload: KnowledgeIngestPayload: {e}"))?;

    run_idempotent(
        &deps.outbox,
        QUEUE_KNOWLEDGE_INGEST,
        &payload.event_key,
        INGEST_LEASE_SECS,
        || async {
            if let Err(err) = execute_knowledge_ingest(&deps, &payload).await {
                let _ = mark_document_ingest_failed(&deps.pg, &payload, &err).await;
                push_knowledge_stream_event(
                    deps.redis_pool.as_ref(),
                    &payload,
                    "failed",
                    0,
                    0,
                    Some(&err),
                )
                .await;
                return Err(err);
            }
            Ok(())
        },
    )
    .await
}

async fn execute_knowledge_ingest(
    deps: &WorkerDeps,
    payload: &KnowledgeIngestPayload,
) -> Result<(), String> {
    // `knowledge.documents.status` CHECK allows ('uploaded','processing','ready','failed');
    // `knowledge.ingestion_jobs.status` CHECK allows ('queued','parsing','indexing','succeeded','failed').
    deps.pg
        .execute_params(
            "UPDATE knowledge.documents \
             SET status = 'processing', parent_chunks = 0, child_chunks = 0 \
             WHERE id::text = $1 AND user_id = $2",
            &[&payload.doc_id, &payload.user_id],
        )
        .await?;
    deps.pg
        .execute_params(
            "UPDATE knowledge.ingestion_jobs \
             SET status = 'indexing', started_at = COALESCE(started_at, NOW()) \
             WHERE doc_id::text = $1 AND user_id = $2 AND status IN ('queued', 'parsing', 'indexing')",
            &[&payload.doc_id, &payload.user_id],
        )
        .await?;
    push_knowledge_stream_event(
        deps.redis_pool.as_ref(),
        payload,
        "indexing",
        0,
        0,
        None,
    )
    .await;

    let minio = deps
        .minio
        .as_ref()
        .ok_or_else(|| "minio client unavailable for knowledge ingest".to_string())?;
    let raw_bytes = minio.get_object(&payload.bucket, &payload.object_key).await?;
    let mineru_token = resolve_mineru_token(deps, payload.user_id).await;
    let is_binary = is_binary_document(&raw_bytes, &payload.file_name, &payload.mime_type);
    let raw_extracted = extract_document_text_with_token(
        &raw_bytes,
        &payload.file_name,
        &payload.mime_type,
        mineru_token.as_deref(),
    )
    .await?;
    let extracted_text =
        super::repair::maybe_repair_extracted_markdown(deps, payload.user_id, is_binary, raw_extracted).await;
    let chunking_cfg = payload.chunking.clone().unwrap_or_default();
    let parent_chunks = chunk_document_with_config(&extracted_text, &payload.file_name, &chunking_cfg);

    // Replace existing parent chunks for idempotent re-ingestion.
    deps.pg
        .execute_params(
            "DELETE FROM knowledge.parent_chunks WHERE doc_id = $1::uuid",
            &[&payload.doc_id],
        )
        .await?;

    let mut pending_chunks: Vec<(String, String, String)> = Vec::new();
    let mut global_child_idx: usize = 0;

    for (p_idx, parent) in parent_chunks.iter().enumerate() {
        let chunk_index = p_idx as i32;
        let rows = deps
            .pg
            .query_params(
                "INSERT INTO knowledge.parent_chunks (doc_id, chunk_index, section_path, content) \
                 VALUES ($1::uuid, $2, $3, $4) \
                 RETURNING id::text AS id",
                &[
                    &payload.doc_id,
                    &chunk_index,
                    &parent.section_path,
                    &parent.content,
                ],
            )
            .await?;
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
        payload.user_id,
        &payload.embedding_model,
        &chunk_texts,
    )
    .await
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
        milvus
            .ensure_collection(DEFAULT_MILVUS_KB_COLLECTION, vector_dim)
            .await?;
        let _ = milvus
            .delete_by_doc_id(DEFAULT_MILVUS_KB_COLLECTION, &payload.doc_id)
            .await;
        for batch in milvus_records.chunks(MILVUS_UPSERT_BATCH_SIZE) {
            let _ = milvus
                .upsert_chunks(DEFAULT_MILVUS_KB_COLLECTION, batch)
                .await?;
        }
    }

    if parent_chunks.is_empty() || milvus_records.is_empty() {
        return Err("文档解析或切块结果为空，未生成可检索片段".to_string());
    }
    let parent_count = parent_chunks.len() as i32;
    let child_count = milvus_records.len() as i32;
    deps.pg
        .execute_params(
            "UPDATE knowledge.documents \
             SET status = 'ready', parent_chunks = $1, child_chunks = $2 \
             WHERE id::text = $3 AND user_id = $4",
            &[&parent_count, &child_count, &payload.doc_id, &payload.user_id],
        )
        .await?;
    deps.pg
        .execute_params(
            "UPDATE knowledge.ingestion_jobs \
             SET status = 'succeeded', lease_token = NULL, lease_until = NULL, \
                 error_message = NULL, finished_at = NOW() \
             WHERE doc_id::text = $1 AND user_id = $2 AND status IN ('queued', 'parsing', 'indexing')",
            &[&payload.doc_id, &payload.user_id],
        )
        .await?;

    push_knowledge_stream_event(
        deps.redis_pool.as_ref(),
        payload,
        "ready",
        parent_count,
        child_count,
        None,
    )
    .await;

    Ok(())
}

async fn mark_document_ingest_failed(
    pg: &PgClient,
    payload: &KnowledgeIngestPayload,
    error: &str,
) -> Result<(), String> {
    let err_trimmed = truncate_utf8(error, 950);
    // Clean up any partial parent_chunks written prior to downstream embedding/Milvus failure.
    let _ = pg
        .execute_params(
            "DELETE FROM knowledge.parent_chunks WHERE doc_id = $1::uuid",
            &[&payload.doc_id],
        )
        .await;
    pg.execute_params(
        "UPDATE knowledge.documents \
         SET status = 'failed', parent_chunks = 0, child_chunks = 0 \
         WHERE id::text = $1 AND user_id = $2",
        &[&payload.doc_id, &payload.user_id],
    )
    .await?;
    pg.execute_params(
        "UPDATE knowledge.ingestion_jobs \
         SET status = 'failed', lease_token = NULL, lease_until = NULL, \
             error_message = $1, finished_at = NOW() \
         WHERE doc_id::text = $2 AND user_id = $3 AND status IN ('queued', 'parsing', 'indexing')",
        &[&err_trimmed, &payload.doc_id, &payload.user_id],
    )
    .await?;
    Ok(())
}

async fn push_knowledge_stream_event(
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
    let _ = pool.xadd_raw(&stream_key, &fields, Some(500)).await;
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
        || name_l.ends_with(".ppt")
        || name_l.ends_with(".png")
        || name_l.ends_with(".jpg")
        || name_l.ends_with(".jpeg");
    let mime_binary = mime_l.contains("application/pdf")
        || mime_l.contains("officedocument")
        || mime_l.contains("msword")
        || mime_l.contains("ms-powerpoint")
        || mime_l.starts_with("image/")
        || matches!(
            mime_l.as_str(),
            "pdf" | "docx" | "pptx" | "xlsx" | "doc" | "ppt" | "png" | "jpg" | "jpeg"
        );
    ext_binary || mime_binary
}

fn mineru_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(MINERU_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

async fn resolve_mineru_token(deps: &WorkerDeps, user_id: i64) -> Option<String> {
    let settings = knowledge_pg::get_user_settings(&deps.pg, user_id).await.ok()?;
    let cipher = StdCipherEngine::new(
        deps.config.active_key_version,
        deps.config.app_secret_key.as_bytes(),
    );
    match knowledge_pg::decrypt_mineru_token(&cipher, &settings) {
        Ok(Some(token)) if !token.trim().is_empty() => Some(token.trim().to_string()),
        Ok(_) => None,
        Err(e) => {
            eprintln!(
                "[knowledge-ingest] failed to decrypt user {} mineru_token: {}",
                user_id, e
            );
            None
        }
    }
}

async fn call_mineru_parse_api(
    mineru_url: &str,
    raw_bytes: &[u8],
    file_name: &str,
    mime_type: &str,
    mineru_token: &str,
) -> Result<String, String> {
    let token = mineru_token.trim();
    if token.is_empty() {
        return Err("未配置个人 MinerU Token，请先在知识库设置中填写".to_string());
    }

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

    let req = mineru_http_client()
        .post(mineru_url.trim())
        .timeout(Duration::from_secs(MINERU_TIMEOUT_SECS))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .header("authorization", format!("Bearer {token}"))
        .body(body);

    let resp = req
        .send()
        .await
        .map_err(|e| format!("MinerU request failed: {e}"))?;
    let status = resp.status().as_u16();
    let resp_text = resp.text().await.unwrap_or_default();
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

async fn extract_document_text_with_options(
    bytes: &[u8],
    file_name: &str,
    mime_type: &str,
    mineru_url: Option<&str>,
    mineru_token: Option<&str>,
) -> Result<String, String> {
    if is_binary_document(bytes, file_name, mime_type) {
        let mineru_url = mineru_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "PDF/Office 二进制解析需配置 MINERU_API_URL".to_string())?;
        let token = mineru_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "未配置个人 MinerU Token，请先在知识库设置中填写".to_string())?;
        return call_mineru_parse_api(mineru_url, bytes, file_name, mime_type, token).await;
    }
    let lossy = String::from_utf8_lossy(bytes);
    Ok(lossy.replace('\0', "").replace("\r\n", "\n"))
}

async fn extract_document_text_with_token(
    bytes: &[u8],
    file_name: &str,
    mime_type: &str,
    mineru_token: Option<&str>,
) -> Result<String, String> {
    let mineru_url = std::env::var("MINERU_API_URL").ok();
    extract_document_text_with_options(
        bytes,
        file_name,
        mime_type,
        mineru_url.as_deref(),
        mineru_token,
    )
    .await
}

#[cfg(test)]
pub(super) async fn extract_document_text(
    bytes: &[u8],
    file_name: &str,
    mime_type: &str,
) -> Result<String, String> {
    extract_document_text_with_options(bytes, file_name, mime_type, None, None).await
}

/// Chunks extracted document text according to the user/KB-configured strategy and window bounds.
pub(super) fn chunk_document_with_config(
    text: &str,
    file_name: &str,
    cfg: &KnowledgeChunkingParams,
) -> Vec<ParentChunkDraft> {
    let child_chars = cfg.child_chunk_size.clamp(128, 2000);
    let overlap_chars = cfg.child_chunk_overlap.min(child_chars.saturating_sub(1)).min(500);
    let max_parent_chars = (child_chars * 3).max(1600);

    if cfg.chunk_strategy == "recursive_character" {
        let trimmed = text.trim();
        let body = if trimmed.is_empty() {
            if file_name.trim().is_empty() {
                "empty document"
            } else {
                file_name.trim()
            }
        } else {
            trimmed
        };
        return split_by_char_window(body, max_parent_chars, 0)
            .into_iter()
            .map(|parent_piece| {
                let children = split_by_char_window(&parent_piece, child_chars, overlap_chars);
                let children = if children.is_empty() {
                    vec![parent_piece.clone()]
                } else {
                    children
                };
                ParentChunkDraft {
                    section_path: Vec::new(),
                    content: parent_piece,
                    children,
                }
            })
            .collect();
    }

    chunk_markdown_parent_child_with_bounds(text, file_name, max_parent_chars, child_chars, overlap_chars)
}

fn chunk_markdown_parent_child_with_bounds(
    text: &str,
    file_name: &str,
    max_parent_chars: usize,
    child_chunk_chars: usize,
    child_overlap_chars: usize,
) -> Vec<ParentChunkDraft> {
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
            if current_buf.chars().count() >= max_parent_chars && trimmed.is_empty() {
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
        for parent_piece in split_by_char_window(&section_text, max_parent_chars, 0) {
            let children =
                split_by_char_window(&parent_piece, child_chunk_chars, child_overlap_chars);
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

#[cfg(test)]
#[path = "ingest_tests.rs"]
mod tests;
