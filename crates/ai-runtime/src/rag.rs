//! Text-chat-only Hybrid RAG pipeline:
//! - MinerU parsing adapter trait (`MinerUParser`).
//! - Contextual Retrieval (<=50-char document context summary prefix per child chunk).
//! - Parent-Child chunker preserving exact page & paragraph provenance anchors.
//! - Milvus native Dense + Sparse (BM25/BGE-M3) hybrid recall + RRF fusion.
//! - `Reranker` trait + exact page/paragraph anchor provenance.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;

/// Channel guard ensuring RAG is strictly restricted to text chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatChannel {
    Text,
    Voice,
}

/// Errors returned by the RAG ingestion and retrieval pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RagError {
    VoiceChannelForbidden,
    ParseFailed(String),
    SummaryFailed(String),
    EmbeddingFailed(String),
    VectorStoreFailed(String),
    RerankFailed(String),
    InvalidConfig(String),
}

impl fmt::Display for RagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RagError::VoiceChannelForbidden => {
                write!(f, "RAG retrieval is strictly forbidden on voice channel")
            }
            RagError::ParseFailed(msg) => write!(f, "MinerU parse failed: {}", msg),
            RagError::SummaryFailed(msg) => write!(f, "Contextual summary failed: {}", msg),
            RagError::EmbeddingFailed(msg) => write!(f, "Embedding failed: {}", msg),
            RagError::VectorStoreFailed(msg) => write!(f, "Milvus hybrid store error: {}", msg),
            RagError::RerankFailed(msg) => write!(f, "Reranker failed: {}", msg),
            RagError::InvalidConfig(msg) => write!(f, "Invalid RAG config: {}", msg),
        }
    }
}

impl Error for RagError {}

/// Exact page and paragraph provenance anchor for citation traceability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceAnchor {
    pub doc_id: String,
    pub doc_title: String,
    pub page_number: u32,
    pub paragraph_start: u32,
    pub paragraph_end: u32,
    pub section_heading: Option<String>,
}

impl SourceAnchor {
    pub fn format_citation(&self) -> String {
        if self.paragraph_start == self.paragraph_end {
            format!(
                "[{} p.{} ¶{}]",
                self.doc_title, self.page_number, self.paragraph_start
            )
        } else {
            format!(
                "[{} p.{} ¶{}-{}]",
                self.doc_title, self.page_number, self.paragraph_start, self.paragraph_end
            )
        }
    }
}

/// A single paragraph extracted by MinerU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedParagraph {
    pub paragraph_index: u32,
    pub text: String,
    pub section_heading: Option<String>,
}

/// A single page extracted by MinerU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPage {
    pub page_number: u32,
    pub paragraphs: Vec<ParsedParagraph>,
}

/// Structured document output produced by `MinerUParser`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDocument {
    pub doc_id: String,
    pub title: String,
    pub pages: Vec<ParsedPage>,
}

/// Decoupled MinerU document parser trait (PDF/DOCX/Markdown/etc.).
pub trait MinerUParser: Send + Sync {
    fn parse_document(
        &self,
        doc_id: &str,
        raw_bytes: &[u8],
        mime_type: &str,
    ) -> Result<ParsedDocument, RagError>;
}

/// Generates a concise (~50-char) document context summary prefix for Contextual Retrieval.
pub trait ContextSummaryGenerator: Send + Sync {
    fn summarize_context(
        &self,
        doc_title: &str,
        parent_text: &str,
        child_text: &str,
    ) -> Result<String, RagError>;
}

/// Default deterministic 50-char context summary generator (usable offline or as fallback).
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultContextSummarizer;

impl ContextSummaryGenerator for DefaultContextSummarizer {
    fn summarize_context(
        &self,
        doc_title: &str,
        parent_text: &str,
        _child_text: &str,
    ) -> Result<String, RagError> {
        let head: String = parent_text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let raw = format!("文档《{}》上下文：{}", doc_title, head);
        Ok(truncate_chars(&raw, CONTEXT_PREFIX_MAX_CHARS))
    }
}

/// Maximum Unicode character length for Contextual Retrieval summary prefixes.
pub const CONTEXT_PREFIX_MAX_CHARS: usize = 50;

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// Parent chunk storing full surrounding context for LLM generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentChunk {
    pub parent_id: String,
    pub doc_id: String,
    pub text: String,
    pub anchor: SourceAnchor,
}

/// Child chunk used for fine-grained dense + sparse indexing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildChunk {
    pub chunk_id: String,
    pub parent_id: String,
    pub raw_text: String,
    /// Document context summary prefix (<=50 Unicode chars).
    pub context_prefix: String,
    /// Concatenation of `context_prefix` and `raw_text` used for embedding.
    pub contextualized_text: String,
    pub anchor: SourceAnchor,
}

/// Configuration for `ParentChildChunker`.
#[derive(Debug, Clone, Copy)]
pub struct ChunkerConfig {
    pub parent_max_chars: usize,
    pub child_max_chars: usize,
    pub child_overlap_chars: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            parent_max_chars: 800,
            child_max_chars: 240,
            child_overlap_chars: 40,
        }
    }
}

/// Splits a `ParsedDocument` into parent chunks and contextualized child chunks
/// while preserving exact page/paragraph anchors.
pub struct ParentChildChunker {
    config: ChunkerConfig,
}

impl ParentChildChunker {
    pub fn new(config: ChunkerConfig) -> Result<Self, RagError> {
        if config.parent_max_chars == 0 || config.child_max_chars == 0 {
            return Err(RagError::InvalidConfig(String::from(
                "parent_max_chars and child_max_chars must be > 0",
            )));
        }
        if config.child_overlap_chars >= config.child_max_chars {
            return Err(RagError::InvalidConfig(String::from(
                "child_overlap_chars must be < child_max_chars",
            )));
        }
        Ok(Self { config })
    }

    pub fn chunk_document(
        &self,
        doc: &ParsedDocument,
        summarizer: &dyn ContextSummaryGenerator,
    ) -> Result<(Vec<ParentChunk>, Vec<ChildChunk>), RagError> {
        let mut parents = Vec::new();
        let mut children = Vec::new();
        let mut parent_seq: usize = 0;

        for page in &doc.pages {
            let mut cur_text = String::new();
            let mut para_start: Option<u32> = None;
            let mut para_end: u32 = 0;
            let mut heading: Option<String> = None;

            for para in &page.paragraphs {
                let trimmed = para.text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let incoming_len = trimmed.chars().count();
                let current_len = cur_text.chars().count();

                if !cur_text.is_empty() && current_len + incoming_len + 1 > self.config.parent_max_chars {
                    let p_start = para_start.unwrap_or(para.paragraph_index);
                    self.emit_parent_and_children(
                        doc,
                        page.page_number,
                        p_start,
                        para_end,
                        heading.clone(),
                        &cur_text,
                        &mut parent_seq,
                        summarizer,
                        &mut parents,
                        &mut children,
                    )?;
                    cur_text.clear();
                    para_start = None;
                    heading = None;
                }

                if para_start.is_none() {
                    para_start = Some(para.paragraph_index);
                }
                if heading.is_none() && para.section_heading.is_some() {
                    heading = para.section_heading.clone();
                }
                if !cur_text.is_empty() {
                    cur_text.push('\n');
                }
                cur_text.push_str(trimmed);
                para_end = para.paragraph_index;
            }

            if !cur_text.is_empty() {
                let p_start = para_start.unwrap_or(1);
                self.emit_parent_and_children(
                    doc,
                    page.page_number,
                    p_start,
                    para_end,
                    heading,
                    &cur_text,
                    &mut parent_seq,
                    summarizer,
                    &mut parents,
                    &mut children,
                )?;
            }
        }

        Ok((parents, children))
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_parent_and_children(
        &self,
        doc: &ParsedDocument,
        page_number: u32,
        paragraph_start: u32,
        paragraph_end: u32,
        section_heading: Option<String>,
        parent_text: &str,
        parent_seq: &mut usize,
        summarizer: &dyn ContextSummaryGenerator,
        parents: &mut Vec<ParentChunk>,
        children: &mut Vec<ChildChunk>,
    ) -> Result<(), RagError> {
        let parent_id = format!("{}:p{}:parent{}", doc.doc_id, page_number, *parent_seq);
        *parent_seq += 1;

        let anchor = SourceAnchor {
            doc_id: doc.doc_id.clone(),
            doc_title: doc.title.clone(),
            page_number,
            paragraph_start,
            paragraph_end,
            section_heading,
        };

        parents.push(ParentChunk {
            parent_id: parent_id.clone(),
            doc_id: doc.doc_id.clone(),
            text: parent_text.to_string(),
            anchor: anchor.clone(),
        });

        let chars: Vec<char> = parent_text.chars().collect();
        let step = self.config.child_max_chars - self.config.child_overlap_chars;
        let mut start = 0usize;
        let mut child_idx = 0usize;

        while start < chars.len() {
            let end = (start + self.config.child_max_chars).min(chars.len());
            let raw_text: String = chars[start..end].iter().collect();
            let raw_prefix = summarizer.summarize_context(&doc.title, parent_text, &raw_text)?;
            let context_prefix = truncate_chars(raw_prefix.trim(), CONTEXT_PREFIX_MAX_CHARS);
            let contextualized_text = format!("[上下文: {}]\n{}", context_prefix, raw_text);

            children.push(ChildChunk {
                chunk_id: format!("{}:child{}", parent_id, child_idx),
                parent_id: parent_id.clone(),
                raw_text,
                context_prefix,
                contextualized_text,
                anchor: anchor.clone(),
            });

            child_idx += 1;
            if end == chars.len() {
                break;
            }
            start += step;
        }

        Ok(())
    }
}

/// Sparse vector representation (BM25 / BGE-M3 lexical weights: `token_id -> weight`).
pub type SparseVector = BTreeMap<u32, f32>;

/// Child chunk enriched with both dense and sparse vectors for Milvus upsert.
#[derive(Debug, Clone)]
pub struct IndexedChildChunk {
    pub chunk: ChildChunk,
    pub dense_vector: Vec<f32>,
    pub sparse_vector: SparseVector,
}

/// Decoupled hybrid embedder producing both dense and sparse (BM25/BGE-M3) vectors.
pub trait HybridEmbedder: Send + Sync {
    fn embed_dense(&self, text: &str) -> Result<Vec<f32>, RagError>;
    fn embed_sparse(&self, text: &str) -> Result<SparseVector, RagError>;
}

/// Single recall hit from either the dense or sparse Milvus index.
#[derive(Debug, Clone)]
pub struct VectorHit {
    pub chunk_id: String,
    pub parent_id: String,
    pub contextualized_text: String,
    pub raw_text: String,
    pub score: f32,
    pub anchor: SourceAnchor,
}

/// Decoupled Milvus native dense + sparse hybrid store trait.
pub trait MilvusHybridStore: Send + Sync {
    fn upsert_chunks(
        &self,
        kb_id: &str,
        parents: &[ParentChunk],
        children: &[IndexedChildChunk],
    ) -> Result<usize, RagError>;

    fn search_dense(
        &self,
        kb_id: &str,
        query_dense: &[f32],
        top_k: usize,
    ) -> Result<Vec<VectorHit>, RagError>;

    fn search_sparse(
        &self,
        kb_id: &str,
        query_sparse: &SparseVector,
        top_k: usize,
    ) -> Result<Vec<VectorHit>, RagError>;

    fn get_parents(&self, kb_id: &str, parent_ids: &[String]) -> Result<HashMap<String, ParentChunk>, RagError>;
}

/// Result of Reciprocal Rank Fusion across dense and sparse recalls.
#[derive(Debug, Clone)]
pub struct FusedHit {
    pub chunk_id: String,
    pub parent_id: String,
    pub contextualized_text: String,
    pub raw_text: String,
    pub rrf_score: f32,
    pub dense_rank: Option<usize>,
    pub sparse_rank: Option<usize>,
    pub anchor: SourceAnchor,
}

/// Reciprocal Rank Fusion (RRF) combining dense and sparse recall lists.
///
/// Score formula: `sum(1.0 / (rrf_k + rank))` with 1-based ranks.
pub fn reciprocal_rank_fusion(
    dense_hits: &[VectorHit],
    sparse_hits: &[VectorHit],
    rrf_k: f32,
    top_k: usize,
) -> Vec<FusedHit> {
    let k = if rrf_k <= 0.0 { 60.0 } else { rrf_k };
    let mut map: HashMap<String, FusedHit> = HashMap::new();

    for (idx, hit) in dense_hits.iter().enumerate() {
        let rank = idx + 1;
        let contrib = 1.0 / (k + rank as f32);
        let entry = map.entry(hit.chunk_id.clone()).or_insert_with(|| FusedHit {
            chunk_id: hit.chunk_id.clone(),
            parent_id: hit.parent_id.clone(),
            contextualized_text: hit.contextualized_text.clone(),
            raw_text: hit.raw_text.clone(),
            rrf_score: 0.0,
            dense_rank: None,
            sparse_rank: None,
            anchor: hit.anchor.clone(),
        });
        entry.rrf_score += contrib;
        entry.dense_rank = Some(rank);
    }

    for (idx, hit) in sparse_hits.iter().enumerate() {
        let rank = idx + 1;
        let contrib = 1.0 / (k + rank as f32);
        let entry = map.entry(hit.chunk_id.clone()).or_insert_with(|| FusedHit {
            chunk_id: hit.chunk_id.clone(),
            parent_id: hit.parent_id.clone(),
            contextualized_text: hit.contextualized_text.clone(),
            raw_text: hit.raw_text.clone(),
            rrf_score: 0.0,
            dense_rank: None,
            sparse_rank: None,
            anchor: hit.anchor.clone(),
        });
        entry.rrf_score += contrib;
        entry.sparse_rank = Some(rank);
    }

    let mut fused: Vec<FusedHit> = map.into_values().collect();
    fused.sort_by(|a, b| {
        b.rrf_score
            .partial_cmp(&a.rrf_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.chunk_id.cmp(&b.chunk_id))
    });
    fused.truncate(top_k);
    fused
}

/// Candidate item passed into the cross-encoder `Reranker`.
#[derive(Debug, Clone)]
pub struct RerankCandidate {
    pub chunk_id: String,
    pub text: String,
}

/// Scored item returned by `Reranker`.
#[derive(Debug, Clone)]
pub struct RerankedScore {
    pub chunk_id: String,
    pub rerank_score: f32,
}

/// Decoupled cross-encoder reranker trait (e.g., BGE-Reranker-v2-M3).
pub trait Reranker: Send + Sync {
    fn rerank(
        &self,
        query: &str,
        candidates: &[RerankCandidate],
        top_n: usize,
    ) -> Result<Vec<RerankedScore>, RagError>;
}

/// Final retrieved passage with parent context and exact page/paragraph provenance.
#[derive(Debug, Clone)]
pub struct RetrievedPassage {
    pub chunk_id: String,
    pub parent_id: String,
    pub child_text: String,
    pub parent_text: String,
    pub rrf_score: f32,
    pub rerank_score: f32,
    pub anchor: SourceAnchor,
}

/// Configuration for `HybridRagPipeline`.
#[derive(Debug, Clone, Copy)]
pub struct HybridRagConfig {
    pub dense_top_k: usize,
    pub sparse_top_k: usize,
    pub rrf_k: f32,
    pub rrf_top_k: usize,
    pub final_top_n: usize,
}

impl Default for HybridRagConfig {
    fn default() -> Self {
        Self {
            dense_top_k: 20,
            sparse_top_k: 20,
            rrf_k: 60.0,
            rrf_top_k: 20,
            final_top_n: 5,
        }
    }
}

/// End-to-end text-chat-only Hybrid RAG pipeline (ingest + retrieve).
pub struct HybridRagPipeline<'a> {
    config: HybridRagConfig,
    embedder: &'a dyn HybridEmbedder,
    store: &'a dyn MilvusHybridStore,
    reranker: &'a dyn Reranker,
}

impl<'a> HybridRagPipeline<'a> {
    pub fn new(
        config: HybridRagConfig,
        embedder: &'a dyn HybridEmbedder,
        store: &'a dyn MilvusHybridStore,
        reranker: &'a dyn Reranker,
    ) -> Self {
        Self {
            config,
            embedder,
            store,
            reranker,
        }
    }

    /// Parses a document via MinerU, applies Contextual Retrieval + Parent-Child chunking,
    /// computes dense & sparse vectors, and upserts into Milvus.
    pub fn ingest_document(
        &self,
        kb_id: &str,
        doc_id: &str,
        raw_bytes: &[u8],
        mime_type: &str,
        parser: &dyn MinerUParser,
        chunker: &ParentChildChunker,
        summarizer: &dyn ContextSummaryGenerator,
    ) -> Result<usize, RagError> {
        let parsed = parser.parse_document(doc_id, raw_bytes, mime_type)?;
        let (parents, children) = chunker.chunk_document(&parsed, summarizer)?;

        let mut indexed = Vec::with_capacity(children.len());
        for child in children {
            let dense_vector = self.embedder.embed_dense(&child.contextualized_text)?;
            let sparse_vector = self.embedder.embed_sparse(&child.contextualized_text)?;
            indexed.push(IndexedChildChunk {
                chunk: child,
                dense_vector,
                sparse_vector,
            });
        }

        self.store.upsert_chunks(kb_id, &parents, &indexed)
    }

    /// Executes native dense + sparse recall, RRF fusion, reranking, and parent expansion.
    /// Strictly rejects `ChatChannel::Voice`.
    pub fn retrieve(
        &self,
        channel: ChatChannel,
        kb_id: &str,
        query: &str,
    ) -> Result<Vec<RetrievedPassage>, RagError> {
        if channel == ChatChannel::Voice {
            return Err(RagError::VoiceChannelForbidden);
        }

        let q_dense = self.embedder.embed_dense(query)?;
        let q_sparse = self.embedder.embed_sparse(query)?;

        let dense_hits = self
            .store
            .search_dense(kb_id, &q_dense, self.config.dense_top_k)?;
        let sparse_hits = self
            .store
            .search_sparse(kb_id, &q_sparse, self.config.sparse_top_k)?;

        let fused = reciprocal_rank_fusion(
            &dense_hits,
            &sparse_hits,
            self.config.rrf_k,
            self.config.rrf_top_k,
        );
        if fused.is_empty() {
            return Ok(Vec::new());
        }

        let candidates: Vec<RerankCandidate> = fused
            .iter()
            .map(|f| RerankCandidate {
                chunk_id: f.chunk_id.clone(),
                text: f.contextualized_text.clone(),
            })
            .collect();

        let reranked = self
            .reranker
            .rerank(query, &candidates, self.config.final_top_n)?;

        let fused_by_id: HashMap<&str, &FusedHit> =
            fused.iter().map(|f| (f.chunk_id.as_str(), f)).collect();

        let mut parent_ids = Vec::new();
        for item in &reranked {
            if let Some(f) = fused_by_id.get(item.chunk_id.as_str()) {
                parent_ids.push(f.parent_id.clone());
            }
        }
        let parents = self.store.get_parents(kb_id, &parent_ids)?;

        let mut passages = Vec::with_capacity(reranked.len());
        for item in reranked {
            if let Some(f) = fused_by_id.get(item.chunk_id.as_str()) {
                let parent_text = parents
                    .get(&f.parent_id)
                    .map(|p| p.text.clone())
                    .unwrap_or_else(|| f.raw_text.clone());
                passages.push(RetrievedPassage {
                    chunk_id: f.chunk_id.clone(),
                    parent_id: f.parent_id.clone(),
                    child_text: f.raw_text.clone(),
                    parent_text,
                    rrf_score: f.rrf_score,
                    rerank_score: item.rerank_score,
                    anchor: f.anchor.clone(),
                });
            }
        }

        Ok(passages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct SimpleMinerU;

    impl MinerUParser for SimpleMinerU {
        fn parse_document(
            &self,
            doc_id: &str,
            raw_bytes: &[u8],
            _mime_type: &str,
        ) -> Result<ParsedDocument, RagError> {
            let text = String::from_utf8(raw_bytes.to_vec())
                .map_err(|e| RagError::ParseFailed(e.to_string()))?;
            let paragraphs = text
                .split("\n\n")
                .enumerate()
                .map(|(i, p)| ParsedParagraph {
                    paragraph_index: (i + 1) as u32,
                    text: p.to_string(),
                    section_heading: Some(String::from("Architecture")),
                })
                .collect();
            Ok(ParsedDocument {
                doc_id: doc_id.to_string(),
                title: String::from("Agent-React Spec"),
                pages: vec![ParsedPage {
                    page_number: 3,
                    paragraphs,
                }],
            })
        }
    }

    struct ToyHybridEmbedder;

    impl HybridEmbedder for ToyHybridEmbedder {
        fn embed_dense(&self, text: &str) -> Result<Vec<f32>, RagError> {
            let has_milvus = if text.contains("Milvus") { 1.0 } else { 0.1 };
            let has_cosy = if text.contains("CosyVoice2") { 1.0 } else { 0.1 };
            Ok(vec![has_milvus, has_cosy])
        }

        fn embed_sparse(&self, text: &str) -> Result<SparseVector, RagError> {
            let mut map = BTreeMap::new();
            if text.contains("Milvus") {
                map.insert(101, 2.0);
            }
            if text.contains("RRF") {
                map.insert(102, 2.5);
            }
            if text.contains("CosyVoice2") {
                map.insert(103, 2.0);
            }
            Ok(map)
        }
    }

    struct InMemoryMilvus {
        parents: Mutex<HashMap<String, ParentChunk>>,
        children: Mutex<Vec<IndexedChildChunk>>,
    }

    impl InMemoryMilvus {
        fn new() -> Self {
            Self {
                parents: Mutex::new(HashMap::new()),
                children: Mutex::new(Vec::new()),
            }
        }
    }

    impl MilvusHybridStore for InMemoryMilvus {
        fn upsert_chunks(
            &self,
            _kb_id: &str,
            parents: &[ParentChunk],
            children: &[IndexedChildChunk],
        ) -> Result<usize, RagError> {
            let mut p_guard = self.parents.lock().unwrap();
            for p in parents {
                p_guard.insert(p.parent_id.clone(), p.clone());
            }
            let mut c_guard = self.children.lock().unwrap();
            c_guard.extend(children.iter().cloned());
            Ok(children.len())
        }

        fn search_dense(
            &self,
            _kb_id: &str,
            query_dense: &[f32],
            top_k: usize,
        ) -> Result<Vec<VectorHit>, RagError> {
            let guard = self.children.lock().unwrap();
            let mut hits: Vec<VectorHit> = guard
                .iter()
                .map(|c| {
                    let dot: f32 = c
                        .dense_vector
                        .iter()
                        .zip(query_dense.iter())
                        .map(|(a, b)| a * b)
                        .sum();
                    VectorHit {
                        chunk_id: c.chunk.chunk_id.clone(),
                        parent_id: c.chunk.parent_id.clone(),
                        contextualized_text: c.chunk.contextualized_text.clone(),
                        raw_text: c.chunk.raw_text.clone(),
                        score: dot,
                        anchor: c.chunk.anchor.clone(),
                    }
                })
                .collect();
            hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap());
            hits.truncate(top_k);
            Ok(hits)
        }

        fn search_sparse(
            &self,
            _kb_id: &str,
            query_sparse: &SparseVector,
            top_k: usize,
        ) -> Result<Vec<VectorHit>, RagError> {
            let guard = self.children.lock().unwrap();
            let mut hits: Vec<VectorHit> = guard
                .iter()
                .map(|c| {
                    let dot: f32 = query_sparse
                        .iter()
                        .map(|(k, w)| c.sparse_vector.get(k).copied().unwrap_or(0.0) * w)
                        .sum();
                    VectorHit {
                        chunk_id: c.chunk.chunk_id.clone(),
                        parent_id: c.chunk.parent_id.clone(),
                        contextualized_text: c.chunk.contextualized_text.clone(),
                        raw_text: c.chunk.raw_text.clone(),
                        score: dot,
                        anchor: c.chunk.anchor.clone(),
                    }
                })
                .filter(|h| h.score > 0.0)
                .collect();
            hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap());
            hits.truncate(top_k);
            Ok(hits)
        }

        fn get_parents(
            &self,
            _kb_id: &str,
            parent_ids: &[String],
        ) -> Result<HashMap<String, ParentChunk>, RagError> {
            let guard = self.parents.lock().unwrap();
            let mut out = HashMap::new();
            for id in parent_ids {
                if let Some(p) = guard.get(id) {
                    out.insert(id.clone(), p.clone());
                }
            }
            Ok(out)
        }
    }

    struct KeywordReranker;

    impl Reranker for KeywordReranker {
        fn rerank(
            &self,
            query: &str,
            candidates: &[RerankCandidate],
            top_n: usize,
        ) -> Result<Vec<RerankedScore>, RagError> {
            let mut scored: Vec<RerankedScore> = candidates
                .iter()
                .map(|c| {
                    let mut score = 0.0f32;
                    for token in query.split_whitespace() {
                        if c.text.contains(token) {
                            score += 1.0;
                        }
                    }
                    RerankedScore {
                        chunk_id: c.chunk_id.clone(),
                        rerank_score: score,
                    }
                })
                .collect();
            scored.sort_by(|a, b| {
                b.rerank_score
                    .partial_cmp(&a.rerank_score)
                    .unwrap()
                    .then_with(|| a.chunk_id.cmp(&b.chunk_id))
            });
            scored.truncate(top_n);
            Ok(scored)
        }
    }

    #[test]
    fn contextual_retrieval_prefix_is_capped_at_50_chars() {
        let parser = SimpleMinerU;
        let doc = parser
            .parse_document(
                "doc1",
                b"Milvus hybrid search combines dense and sparse RRF fusion.\n\nCosyVoice2 streams 24kHz PCM.",
                "text/plain",
            )
            .unwrap();
        let chunker = ParentChildChunker::new(ChunkerConfig {
            parent_max_chars: 120,
            child_max_chars: 60,
            child_overlap_chars: 10,
        })
        .unwrap();
        let (parents, children) = chunker
            .chunk_document(&doc, &DefaultContextSummarizer)
            .unwrap();
        assert!(!parents.is_empty());
        assert!(!children.is_empty());
        for child in &children {
            assert!(child.context_prefix.chars().count() <= CONTEXT_PREFIX_MAX_CHARS);
            assert!(child.contextualized_text.starts_with("[上下文: "));
            assert_eq!(child.anchor.page_number, 3);
        }
    }

    #[test]
    fn hybrid_rag_forbids_voice_and_returns_exact_anchor_provenance() {
        let store = InMemoryMilvus::new();
        let embedder = ToyHybridEmbedder;
        let reranker = KeywordReranker;
        let pipeline = HybridRagPipeline::new(HybridRagConfig::default(), &embedder, &store, &reranker);

        let chunker = ParentChildChunker::new(ChunkerConfig {
            parent_max_chars: 80,
            child_max_chars: 70,
            child_overlap_chars: 10,
        })
        .unwrap();

        let count = pipeline
            .ingest_document(
                "kb_main",
                "doc_arch",
                b"Milvus native hybrid retrieval fuses dense vectors and BM25 RRF.\n\nCosyVoice2 handles 24kHz mono PCM speech output.",
                "text/plain",
                &SimpleMinerU,
                &chunker,
                &DefaultContextSummarizer,
            )
            .unwrap();
        assert!(count >= 2);

        // Voice channel is strictly forbidden.
        assert_eq!(
            pipeline
                .retrieve(ChatChannel::Voice, "kb_main", "Milvus RRF")
                .err(),
            Some(RagError::VoiceChannelForbidden)
        );

        // Text channel retrieves with parent expansion and exact page/paragraph provenance.
        let passages = pipeline
            .retrieve(ChatChannel::Text, "kb_main", "Milvus RRF")
            .unwrap();
        assert!(!passages.is_empty());
        assert!(passages[0].child_text.contains("Milvus"));
        assert_eq!(passages[0].anchor.page_number, 3);
        assert_eq!(passages[0].anchor.paragraph_start, 1);
        assert_eq!(
            passages[0].anchor.format_citation(),
            "[Agent-React Spec p.3 ¶1]"
        );
    }

    #[test]
    fn rrf_fusion_boosts_items_matching_both_dense_and_sparse() {
        let anchor = SourceAnchor {
            doc_id: String::from("d"),
            doc_title: String::from("T"),
            page_number: 1,
            paragraph_start: 1,
            paragraph_end: 1,
            section_heading: None,
        };
        let mk = |id: &str| VectorHit {
            chunk_id: id.to_string(),
            parent_id: String::from("p"),
            contextualized_text: id.to_string(),
            raw_text: id.to_string(),
            score: 1.0,
            anchor: anchor.clone(),
        };

        let dense = vec![mk("only_dense"), mk("both")];
        let sparse = vec![mk("both"), mk("only_sparse")];
        let fused = reciprocal_rank_fusion(&dense, &sparse, 60.0, 3);
        assert_eq!(fused[0].chunk_id, "both");
        assert_eq!(fused[0].dense_rank, Some(2));
        assert_eq!(fused[0].sparse_rank, Some(1));
    }

    #[test]
    fn contextual_prefix_rescues_split_child_chunk_recall() {
        let store = InMemoryMilvus::new();
        let embedder = ToyHybridEmbedder;
        let reranker = KeywordReranker;
        let pipeline = HybridRagPipeline::new(
            HybridRagConfig::default(),
            &embedder,
            &store,
            &reranker,
        );
        let chunker = ParentChildChunker::new(ChunkerConfig {
            parent_max_chars: 120,
            child_max_chars: 50,
            child_overlap_chars: 5,
        })
        .unwrap();

        pipeline
            .ingest_document(
                "kb_ctx",
                "doc_ctx",
                b"Milvus native hybrid retrieval fuses dense vectors and BM25 RRF.",
                "text/plain",
                &SimpleMinerU,
                &chunker,
                &DefaultContextSummarizer,
            )
            .unwrap();

        let passages = pipeline
            .retrieve(ChatChannel::Text, "kb_ctx", "Milvus RRF")
            .unwrap();
        assert!(!passages.is_empty());
        // Tail child chunk only has "BM25 RRF." in raw_text, but Contextual Retrieval
        // prefix brings "Milvus" from the parent so it ranks #1 and expands full parent_text.
        assert!(passages[0].child_text.contains("RRF"));
        assert!(passages[0].parent_text.contains("Milvus"));
        assert!(passages[0].parent_text.contains("RRF"));
    }
}
