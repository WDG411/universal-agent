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

export interface ChatStreamRequest {
  thread_id: string;
  message: string;
  agent_id: string;
  kb_ids?: string[];
  models?: ModelSelections;
}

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
export type DocumentIndexStatus = 'processing' | 'ready' | 'failed';

export interface KnowledgeRetrievalConfig {
  chunk_strategy: ChunkStrategy;
  child_chunk_size: number;
  child_chunk_overlap: number;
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
