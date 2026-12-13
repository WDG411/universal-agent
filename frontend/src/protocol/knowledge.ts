export type DocumentStatus = 'ready' | 'indexing' | 'failed';

export interface KnowledgeBase {
  id: string;
  name: string;
  description: string;
  doc_count: number;
  chunk_count: number;
  updated_at: string;
}

export interface KnowledgeDocument {
  id: string;
  kb_id: string;
  title: string;
  file_name: string;
  mime_type: string;
  size_bytes: number;
  page_count: number;
  chunk_count: number;
  status: DocumentStatus;
  created_at: string;
}

export interface HybridSearchRequest {
  kb_id: string;
  query: string;
  top_k?: number;
  alpha?: number;
}

export interface HybridSearchHit {
  chunk_id: string;
  doc_id: string;
  doc_title: string;
  page_number: number;
  content: string;
  dense_score: number;
  sparse_score: number;
  fused_score: number;
}

export interface HybridSearchResponse {
  query: string;
  kb_id: string;
  elapsed_ms: number;
  hits: HybridSearchHit[];
}
