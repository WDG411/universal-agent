// 镜像 HTTP 请求与响应 DTO。网络字段保留 snake_case，避免业务组件重复转换。

import type { InterruptPayload, KnowledgeSource, JsonObject, JsonValue, ResumeDecision } from './events';

export interface ApiErrorBody {
  code: string;
  message: string;
  detail?: JsonValue;
}

export interface OkResponse {
  ok: boolean;
}

export interface UserInfo {
  id: number;
  username: string;
  created_at?: string | null;
}

export interface RegisterRequest {
  username: string;
  password: string;
}

export interface LoginRequest {
  username: string;
  password: string;
}

export interface LoginResponse {
  access_token: string;
  token_type: string;
  user: UserInfo;
}

export interface ChatThreadItem {
  thread_id: string;
  title: string;
  created_at: string;
  updated_at: string;
}

export interface CreateThreadRequest {
  title?: string;
}

export interface RenameThreadRequest {
  thread_id: string;
  title: string;
}

export interface DeleteThreadRequest {
  thread_id: string;
}

export interface ToolCallItem {
  tool_call_id: string;
  name: string;
  args: JsonObject;
  output?: string | null;
  is_error: boolean;
  sources?: KnowledgeSource[];
}

export interface ProgressItem {
  progress_id: string;
  text: string;
}

export interface MessageItem {
  id: string;
  role: 'user' | 'assistant';
  content: string;
  reasoning?: string | null;
  tool_calls: ToolCallItem[];
  progress?: ProgressItem[];
  duration_ms?: number | null;
}

// 历史和未决 HITL 通过同一个快照同步。
export interface ThreadMessagesResponse {
  thread_id: string;
  messages: MessageItem[];
  pending_interrupt: InterruptPayload | null;
}

export interface ThreadStateResponse {
  thread_id: string;
  next_nodes: string[];
  checkpoint_id: string | null;
  values: JsonObject;
}

// 新一轮接收显式入口、知识库 ID 和可选模型覆盖。
export interface ChatStreamRequest {
  thread_id: string;
  message: string;
  agent_id: string;
  kb_ids?: string[];
  models?: ModelSelections;
}

// 用中断 ID 定位此前挂起的运行，服务端恢复原轮配置。
export interface ChatResumeRequest {
  thread_id: string;
  interrupt_id: string;
  decision: ResumeDecision;
  agent_id: string;
  kb_ids?: string[];
}

export type ModelRole =
  | 'router'
  | 'default_chat'
  | 'reviewer'
  | 'title'
  | 'query_expansion'
  | 'embedding'
  | 'rerank';

export type ModelSelections = Partial<Record<ModelRole, string>>;

export interface ModelRoleOptions {
  role: ModelRole;
  label: string;
  kind: 'chat' | 'embedding' | 'rerank';
  default_model: string;
  models: string[];
}

export interface ModelMetaResponse {
  loaded_models: string[];
  roles: Record<string, string>;
  role_options: ModelRoleOptions[];
}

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
}

export interface RecommendChunkingRequest {
  doc_id: string;
}

export interface ChunkingRecommendation {
  chunking: ChunkingConfig;
  reason: string;
}

// 缺省 chunking 表示使用库当前预设，显式值仅影响此文档。
export interface IngestDocumentRequest {
  doc_id: string;
  chunking?: ChunkingConfig;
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
