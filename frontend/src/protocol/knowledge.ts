// 知识库管理、文档入库配置、召回预览与 MinerU 设置 HTTP DTO。

export type ChunkStrategy = 'parent_child_markdown' | 'recursive_character';
// uploaded 表示待用户确认；processing 表示已交给后台队列。
export type DocumentIndexStatus = 'uploaded' | 'processing' | 'ready' | 'failed';

export interface ChunkingConfig {
  chunk_strategy: ChunkStrategy;
  child_chunk_size: number;
  child_chunk_overlap: number;
}

export interface KnowledgeRetrievalConfig extends ChunkingConfig {
  embedding_model: string;
  hybrid_bm25: boolean;
  rerank_enabled: boolean;
  rerank_model: string;
  top_k: number;
  query_strategy?: 'single' | 'multi_query';
}

export interface KnowledgeDocumentItem {
  doc_id: string;
  name: string;
  size_bytes: number;
  file_type: string;
  parent_chunks: number;
  child_chunks: number;
  enabled: boolean;
  status: DocumentIndexStatus;
  embedding_model?: string | null;
  error_message?: string | null;
  ingest_stage?: 'queued' | 'parsing' | 'indexing' | null;
  pages_done?: number | null;
  pages_total?: number | null;
  uploaded_at: string;
}

export interface KnowledgeBaseItem {
  kb_id: string;
  name: string;
  description: string;
  updated_at: string;
  config: KnowledgeRetrievalConfig;
  documents: KnowledgeDocumentItem[];
}

export interface CreateKnowledgeBaseRequest {
  name: string;
  description?: string;
}

export interface UpdateKnowledgeBaseRequest {
  kb_id: string;
  name: string;
  description?: string;
}

export interface UpdateKnowledgeConfigRequest {
  kb_id: string;
  config: KnowledgeRetrievalConfig;
}

export interface DeleteKnowledgeBaseRequest {
  kb_id: string;
}

export interface ToggleDocumentRequest {
  doc_id: string;
  enabled: boolean;
}

export interface DeleteDocumentRequest {
  doc_id: string;
}

export interface RetryDocumentRequest {
  doc_id: string;
  embedding_model?: string;
}

export interface RecommendChunkingRequest {
  doc_id: string;
}

export interface ChunkingRecommendation {
  chunking: ChunkingConfig;
  reason: string;
}

// 缺省 chunking 与 embedding_model 时使用库当前预设或全局默认向量职责；显式值仅影响此文档。
export interface IngestDocumentRequest {
  doc_id: string;
  chunking?: ChunkingConfig;
  embedding_model?: string;
}

export interface RetrievePreviewRequest {
  query: string;
  kb_ids: string[];
  top_k?: number;
}

export interface RetrievedChunkItem {
  parent_id: string;
  kb_id: string;
  doc_id: string;
  file_name: string;
  section_path: string[];
  content: string;
  score: number;
}

export interface KnowledgeFeatureStatusResponse {
  enabled: boolean;
}

export interface KnowledgeSettingsResponse {
  has_mineru_token: boolean;
  mineru_token: string | null;
  updated_at: string | null;
}

export interface UpdateKnowledgeSettingsRequest {
  mineru_token: string;
}
