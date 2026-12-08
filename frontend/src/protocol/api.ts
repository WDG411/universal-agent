// 镜像 HTTP 请求与响应 DTO。网络字段保留 snake_case，避免业务组件重复转换。
// 系统控制台相关 DTO 已按域拆至 ./console.ts 并统一重导出，保持既有导入路径零破坏。

import type { InterruptPayload, KnowledgeSource, JsonObject, JsonValue, ResumeDecision } from './events';

export * from './console';

export interface ApiErrorBody {
  code: string;
  message: string;
  detail?: JsonValue;
}

export interface OkResponse {
  ok: boolean;
}

export interface RegistrationStatusResponse {
  registration_enabled: boolean;
}

export interface AvailabilityCheckResponse {
  username_available?: boolean | null;
  email_available?: boolean | null;
}

export interface SendEmailCodeRequest {
  email: string;
}

export interface SendEmailCodeResponse {
  ok: boolean;
  cooldown_seconds: number;
}

export interface UserInfo {
  id: number;
  username: string;
  email: string;
  roles: string[];
  permissions: string[];
  created_at?: string | null;
}

export interface RegisterRequest {
  username: string;
  email: string;
  email_code: string;
  password: string;
}

export interface LoginRequest {
  username: string;
  password: string;
}

// 登录与刷新使用同一个公开响应，浏览器单独保存 HttpOnly 刷新 Cookie。
export interface LoginResponse {
  access_token: string;
  token_type: string;
  user: UserInfo;
}

export interface ChatThreadItem {
  thread_id: string;
  title: string;
  is_pinned?: boolean;
  pinned_at?: string | null;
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

export interface PinThreadRequest {
  thread_id: string;
  pinned: boolean;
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

export interface ComplianceViolation {
  violated_rules: string[];
  reason?: string;
  notice: string;
}

export interface MessageItem {
  id: string;
  role: 'user' | 'assistant';
  content: string;
  reasoning?: string | null;
  tool_calls: ToolCallItem[];
  progress?: ProgressItem[];
  compliance_violation?: ComplianceViolation | null;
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

// 新一轮接收知识库 ID 和可选模型覆盖。
export interface ChatStreamRequest {
  thread_id: string;
  message: string;
  kb_ids?: string[];
  models?: ModelSelections;
  voice_mode?: boolean;
}

// 用中断 ID 定位此前挂起的运行，服务端恢复原轮配置。
export interface ChatResumeRequest {
  thread_id: string;
  interrupt_id: string;
  decision: ResumeDecision;
}

export type ModelRole =
  | 'router'
  | 'chitchat'
  | 'normal'
  | 'reviewer'
  | 'query_expansion'
  | 'embedding'
  | 'rerank';

export type ModelSelections = Partial<Record<ModelRole, string>>;

export type ModelRoleGroup = 'graph' | 'knowledge';

export interface ModelRoleOptions {
  role: ModelRole;
  label: string;
  kind: 'chat' | 'embedding' | 'rerank';
  group: ModelRoleGroup;
  default_model: string;
  models: string[];
}

export interface ModelMetaResponse {
  loaded_models: string[];
  roles: Record<string, string>;
  role_options: ModelRoleOptions[];
  model_labels: Record<string, string>;
}

// 模型 ID 只用于引用。连接和模型参数均从设置页管理。
export type ModelKind = ModelRoleOptions['kind'] | 'asr' | 'tts' | 'vision';
export type CatalogRole = ModelRole | 'chunking_advisor' | 'document_repair';
export type ModelProvider = 'ollama' | 'dashscope' | 'openai' | 'deepseek';

export interface ModelParameters {
  display_name: string;
  upstream_name: string;
  enabled: boolean;
  temperature: number | null;
  max_tokens: number | null;
  disable_thinking: boolean;
}

export interface ModelCreate extends ModelParameters {
  platform_id: string;
  kind: ModelKind;
  dimensions: number | null;
}

export interface ModelUpdate extends ModelCreate {
  id: string;
}

export interface ModelEntry extends ModelCreate {
  id: string;
  quota_total?: number | null;
  quota_used?: number;
  quota_remaining?: number | null;
  quota_unit?: string | null;
  quota_reset_policy?: string | null;
  quota_expires_at?: string | null;
  quota_exhausted?: boolean;
}

export interface PlatformCreate {
  name: string;
  provider: ModelProvider;
  base_url: string | null;
  api_key?: string | null;
}

export interface PlatformUpdate extends PlatformCreate {
  id: string;
}

export interface PlatformDelete {
  id: string;
  model_ids: string[];
  force?: boolean;
}

export interface CatalogReferences {
  roles: string[];
  knowledge_bases: string[];
  ingestion_jobs: Array<{ file_name: string; knowledge_base: string; status: string }>;
}

export interface ModelPlatform extends Omit<PlatformCreate, 'api_key'> {
  id: string;
  has_api_key: boolean;
  api_key?: string | null;
}

export interface BailianPriceView {
  type: string;
  price: string;
  price_unit: string;
  price_name: string;
  range_name: string;
}

export interface BailianModelQuotaView {
  model: string;
  name: string;
  context_window?: number | null;
  max_input_tokens?: number | null;
  max_output_tokens?: number | null;
  request_limit?: number | null;
  request_limit_period?: number | null;
  usage_limit?: number | null;
  usage_limit_field?: string | null;
  usage_limit_period?: number | null;
  workspace_request_limit?: number | null;
  workspace_usage_limit?: number | null;
  prices: BailianPriceView[];
}

export interface BailianPlatformQuotasResponse extends OkResponse {
  platform_id: string;
  models: BailianModelQuotaView[];
}

export interface ImportBailianResponse extends OkResponse {
  added_models: number;
}

export interface ModelSaveResponse extends OkResponse {
  reindex_documents?: number;
}

export interface ClearLocalVoiceProfilesResponse extends OkResponse {
  removed_voice_profiles: number;
}

export interface ModelProviderOption {
  name: ModelProvider;
  label: string;
  kinds: ModelKind[];
  requires_api_key: boolean;
  default_base_url: string;
}

export interface ModelRoleBinding {
  role: CatalogRole;
  group: ModelRoleGroup;
  label: string;
  kind: ModelRoleOptions['kind'];
  model_id: string;
}

export interface ModelConsoleResponse {
  can_manage: boolean;
  models: ModelEntry[];
  platforms: ModelPlatform[];
  providers: ModelProviderOption[];
  roles: ModelRoleBinding[];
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

export interface KnowledgeSettingsResponse {
  has_mineru_token: boolean;
  mineru_token: string | null;
  updated_at: string | null;
}

export interface UpdateKnowledgeSettingsRequest {
  mineru_token: string;
}
