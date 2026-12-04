// 镜像 HTTP 请求与响应 DTO。网络字段保留 snake_case，避免业务组件重复转换。

import type { InterruptPayload, KnowledgeSource, JsonObject, JsonValue, ResumeDecision } from './events';  // 引入 ./events 提供的能力。

export interface ApiErrorBody {  // 定义 ApiErrorBody 所使用的字段或可选类型。
  code: string;  // 提供 code 的值或类型约束。
  message: string;  // 记录用户发出的本轮消息。
  detail?: JsonValue;  // 提供 detail 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface OkResponse {  // 定义 OkResponse 所使用的字段或可选类型。
  ok: boolean;  // 提供 ok 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface UserInfo {
  id: number;
  username: string;
  roles: string[];
  permissions: string[];
  created_at?: string | null;
}  // 结束或衔接当前声明、表达式或组件参数。

export interface RegisterRequest {  // 定义 RegisterRequest 所使用的字段或可选类型。
  username: string;  // 提供 username 的值或类型约束。
  password: string;  // 提供 password 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface LoginRequest {  // 定义 LoginRequest 所使用的字段或可选类型。
  username: string;  // 提供 username 的值或类型约束。
  password: string;  // 提供 password 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

// 登录与刷新使用同一个公开响应，浏览器单独保存 HttpOnly 刷新 Cookie。
export interface LoginResponse {  // 定义 LoginResponse 所使用的字段或可选类型。
  access_token: string;  // 提供 access_token 的值或类型约束。
  token_type: string;  // 提供 token_type 的值或类型约束。
  user: UserInfo;  // 提供 user 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ChatThreadItem {  // 定义 ChatThreadItem 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
  title: string;  // 记录用于标题或弹窗的简短名称。
  created_at: string;  // 记录资源创建时间。
  updated_at: string;  // 记录最近更新时间。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface CreateThreadRequest {  // 定义 CreateThreadRequest 所使用的字段或可选类型。
  title?: string;  // 记录用于标题或弹窗的简短名称。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface RenameThreadRequest {  // 定义 RenameThreadRequest 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
  title: string;  // 记录用于标题或弹窗的简短名称。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface DeleteThreadRequest {  // 定义 DeleteThreadRequest 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ToolCallItem {  // 定义 ToolCallItem 所使用的字段或可选类型。
  tool_call_id: string;  // 提供 tool_call_id 的值或类型约束。
  name: string;  // 提供 name 的值或类型约束。
  args: JsonObject;  // 提供 args 的值或类型约束。
  output?: string | null;  // 提供 output 的值或类型约束。
  is_error: boolean;  // 提供 is_error 的值或类型约束。
  sources?: KnowledgeSource[];  // 提供 sources 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ProgressItem {  // 定义 ProgressItem 所使用的字段或可选类型。
  progress_id: string;  // 提供 progress_id 的值或类型约束。
  text: string;  // 提供 text 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface MessageItem {  // 定义 MessageItem 所使用的字段或可选类型。
  id: string;  // 提供 id 的值或类型约束。
  role: 'user' | 'assistant';  // 记录执行职责。
  content: string;  // 记录面向用户的正文或流片段。
  reasoning?: string | null;  // 提供 reasoning 的值或类型约束。
  tool_calls: ToolCallItem[];  // 提供 tool_calls 的值或类型约束。
  progress?: ProgressItem[];  // 提供 progress 的值或类型约束。
  duration_ms?: number | null;  // 提供 duration_ms 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

// 历史和未决 HITL 通过同一个快照同步。
export interface ThreadMessagesResponse {  // 定义 ThreadMessagesResponse 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
  messages: MessageItem[];  // 记录按时间排列的消息。
  pending_interrupt: InterruptPayload | null;  // 提供 pending_interrupt 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ThreadStateResponse {  // 定义 ThreadStateResponse 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
  next_nodes: string[];  // 提供 next_nodes 的值或类型约束。
  checkpoint_id: string | null;  // 提供 checkpoint_id 的值或类型约束。
  values: JsonObject;  // 提供 values 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

// 新一轮接收知识库 ID 和可选模型覆盖。
export interface ChatStreamRequest {  // 定义 ChatStreamRequest 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
  message: string;  // 记录用户发出的本轮消息。
  kb_ids?: string[];  // 提供 kb_ids 的值或类型约束。
  models?: ModelSelections;  // 提供 models 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

// 用中断 ID 定位此前挂起的运行，服务端恢复原轮配置。
export interface ChatResumeRequest {  // 定义 ChatResumeRequest 所使用的字段或可选类型。
  thread_id: string;  // 记录服务端会话 ID。
  interrupt_id: string;  // 记录定位待恢复中断的 ID。
  decision: ResumeDecision;  // 提供 decision 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export type ModelRole =  // 定义 ModelRole 所使用的字段或可选类型。
  | 'router'  // 允许这一个类型或状态分支。
  | 'chitchat'  // 允许这一个类型或状态分支。
  | 'normal'  // 允许这一个类型或状态分支。
  | 'reviewer'  // 允许这一个类型或状态分支。
  | 'query_expansion'  // 允许这一个类型或状态分支。
  | 'embedding'  // 允许这一个类型或状态分支。
  | 'rerank';  // 允许这一个类型或状态分支。

export type ModelSelections = Partial<Record<ModelRole, string>>;  // 定义 ModelSelections 所使用的字段或可选类型。

export type ModelRoleGroup = 'graph' | 'knowledge';  // 定义 ModelRoleGroup 所使用的字段或可选类型。

export interface ModelRoleOptions {  // 定义 ModelRoleOptions 所使用的字段或可选类型。
  role: ModelRole;  // 记录执行职责。
  label: string;  // 提供 label 的值或类型约束。
  kind: 'chat' | 'embedding' | 'rerank';  // 记录载荷类型标识。
  group: ModelRoleGroup;  // 记录模型的对话流程或知识库分组。
  default_model: string;  // 提供 default_model 的值或类型约束。
  models: string[];  // 提供 models 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ModelMetaResponse {  // 定义 ModelMetaResponse 所使用的字段或可选类型。
  loaded_models: string[];  // 提供 loaded_models 的值或类型约束。
  roles: Record<string, string>;  // 提供 roles 的值或类型约束。
  role_options: ModelRoleOptions[];  // 记录后端按职责返回的模型候选项。
  model_labels: Record<string, string>;  // 记录内部模型 ID 到显示名称的映射。
}  // 结束或衔接当前声明、表达式或组件参数。

// 模型 ID 只用于引用。连接和模型参数均从设置页管理。
export type ModelKind = ModelRoleOptions['kind'] | 'asr' | 'tts';
export type CatalogRole = ModelRole | 'chunking_advisor';  // 定义 CatalogRole 所使用的字段或可选类型。
export type ModelProvider = 'ollama' | 'dashscope' | 'openai' | 'deepseek';  // 定义 ModelProvider 所使用的字段或可选类型。

export interface ModelParameters {  // 定义 ModelParameters 所使用的字段或可选类型。
  display_name: string;  // 记录界面显示名称。
  upstream_name: string;  // 提供 upstream_name 的值或类型约束。
  enabled: boolean;  // 记录是否启用这项能力。
  temperature: number | null;  // 提供 temperature 的值或类型约束。
  max_tokens: number | null;  // 提供 max_tokens 的值或类型约束。
  disable_thinking: boolean;  // 提供 disable_thinking 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ModelCreate extends ModelParameters {  // 定义 ModelCreate 所使用的字段或可选类型。
  platform_id: string;  // 提供 platform_id 的值或类型约束。
  kind: ModelKind;  // 记录载荷类型标识。
  dimensions: number | null;  // 提供 dimensions 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ModelUpdate extends ModelCreate {  // 定义 ModelUpdate 所使用的字段或可选类型。
  id: string;  // 提供 id 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ModelEntry extends ModelCreate {  // 定义 ModelEntry 所使用的字段或可选类型。
  id: string;  // 提供 id 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface PlatformCreate {  // 定义 PlatformCreate 所使用的字段或可选类型。
  name: string;  // 提供 name 的值或类型约束。
  provider: ModelProvider;  // 记录上游连接使用的模型提供商。
  base_url: string | null;  // 记录平台连接的基础地址。
  api_key?: string | null;  // 记录编辑平台时提交的上游密钥。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface PlatformUpdate extends PlatformCreate {  // 定义 PlatformUpdate 所使用的字段或可选类型。
  id: string;  // 提供 id 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface PlatformDelete {
  id: string;
  model_ids: string[];
}

export interface CatalogReferences {
  roles: string[];
  knowledge_bases: string[];
  ingestion_jobs: Array<{ file_name: string; knowledge_base: string; status: string }>;
}

export interface ModelPlatform extends Omit<PlatformCreate, 'api_key'> {  // 定义 ModelPlatform 所使用的字段或可选类型。
  id: string;  // 提供 id 的值或类型约束。
  has_api_key: boolean;  // 记录平台是否已保存密钥的标记。
  api_key?: string | null;  // 回显当前账号已保存的平台密钥。
}  // 结束或衔接当前声明、表达式或组件参数。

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

export interface ModelSaveResponse extends OkResponse {  // 定义 ModelSaveResponse 所使用的字段或可选类型。
  reindex_documents?: number;  // 提供 reindex_documents 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ClearLocalVoiceProfilesResponse extends OkResponse {
  removed_voice_profiles: number;
}

export interface ModelProviderOption {  // 定义 ModelProviderOption 所使用的字段或可选类型。
  name: ModelProvider;  // 提供 name 的值或类型约束。
  label: string;  // 提供 label 的值或类型约束。
  kinds: ModelKind[];  // 提供 kinds 的值或类型约束。
  requires_api_key: boolean;
  default_base_url: string;  // 提供 default_base_url 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ModelRoleBinding {  // 定义 ModelRoleBinding 所使用的字段或可选类型。
  role: CatalogRole;  // 记录执行职责。
  group: ModelRoleGroup;  // 记录模型的对话流程或知识库分组。
  label: string;  // 提供 label 的值或类型约束。
  kind: ModelRoleOptions['kind'];
  model_id: string;  // 记录用于提交和关联的内部模型 ID。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ModelConsoleResponse {  // 定义 ModelConsoleResponse 所使用的字段或可选类型。
  can_manage: boolean;  // 提供 can_manage 的值或类型约束。
  models: ModelEntry[];  // 提供 models 的值或类型约束。
  platforms: ModelPlatform[];  // 提供 platforms 的值或类型约束。
  providers: ModelProviderOption[];  // 提供 providers 的值或类型约束。
  roles: ModelRoleBinding[];  // 提供 roles 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export type ChunkStrategy = 'parent_child_markdown' | 'recursive_character';  // 定义 ChunkStrategy 所使用的字段或可选类型。
// uploaded 表示待用户确认；processing 表示已交给后台队列。
export type DocumentIndexStatus = 'uploaded' | 'processing' | 'ready' | 'failed';  // 定义 DocumentIndexStatus 所使用的字段或可选类型。

export interface ChunkingConfig {  // 定义 ChunkingConfig 所使用的字段或可选类型。
  chunk_strategy: ChunkStrategy;  // 记录切分时使用的策略。
  child_chunk_size: number;  // 记录子块最大长度。
  child_chunk_overlap: number;  // 记录相邻子块的重叠长度。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface KnowledgeRetrievalConfig extends ChunkingConfig {  // 定义 KnowledgeRetrievalConfig 所使用的字段或可选类型。
  embedding_model: string;  // 记录知识库索引向量模型。
  hybrid_bm25: boolean;  // 提供 hybrid_bm25 的值或类型约束。
  rerank_enabled: boolean;  // 提供 rerank_enabled 的值或类型约束。
  rerank_model: string;  // 记录候选片段的重排模型。
  top_k: number;  // 提供 top_k 的值或类型约束。
  query_strategy?: 'single' | 'multi_query';  // 提供 query_strategy 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface KnowledgeDocumentItem {  // 定义 KnowledgeDocumentItem 所使用的字段或可选类型。
  doc_id: string;  // 记录文档 ID。
  name: string;  // 提供 name 的值或类型约束。
  size_bytes: number;  // 提供 size_bytes 的值或类型约束。
  file_type: string;  // 提供 file_type 的值或类型约束。
  parent_chunks: number;  // 提供 parent_chunks 的值或类型约束。
  child_chunks: number;  // 提供 child_chunks 的值或类型约束。
  enabled: boolean;  // 记录是否启用这项能力。
  status: DocumentIndexStatus;  // 记录当前执行或资源状态。
  error_message?: string | null;  // 提供 error_message 的值或类型约束。
  ingest_stage?: 'queued' | 'parsing' | 'indexing' | null;  // 提供 ingest_stage 的值或类型约束。
  pages_done?: number | null;  // 提供 pages_done 的值或类型约束。
  pages_total?: number | null;  // 提供 pages_total 的值或类型约束。
  uploaded_at: string;  // 提供 uploaded_at 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface KnowledgeBaseItem {  // 定义 KnowledgeBaseItem 所使用的字段或可选类型。
  kb_id: string;  // 记录知识库 ID。
  name: string;  // 提供 name 的值或类型约束。
  description: string;  // 记录补充控件或业务信息的说明。
  updated_at: string;  // 记录最近更新时间。
  config: KnowledgeRetrievalConfig;  // 提供 config 的值或类型约束。
  documents: KnowledgeDocumentItem[];  // 提供 documents 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface CreateKnowledgeBaseRequest {  // 定义 CreateKnowledgeBaseRequest 所使用的字段或可选类型。
  name: string;  // 提供 name 的值或类型约束。
  description?: string;  // 记录补充控件或业务信息的说明。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface UpdateKnowledgeConfigRequest {  // 定义 UpdateKnowledgeConfigRequest 所使用的字段或可选类型。
  kb_id: string;  // 记录知识库 ID。
  config: KnowledgeRetrievalConfig;  // 提供 config 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface DeleteKnowledgeBaseRequest {  // 定义 DeleteKnowledgeBaseRequest 所使用的字段或可选类型。
  kb_id: string;  // 记录知识库 ID。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ToggleDocumentRequest {  // 定义 ToggleDocumentRequest 所使用的字段或可选类型。
  doc_id: string;  // 记录文档 ID。
  enabled: boolean;  // 记录是否启用这项能力。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface DeleteDocumentRequest {  // 定义 DeleteDocumentRequest 所使用的字段或可选类型。
  doc_id: string;  // 记录文档 ID。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface RetryDocumentRequest {  // 定义 RetryDocumentRequest 所使用的字段或可选类型。
  doc_id: string;  // 记录文档 ID。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface RecommendChunkingRequest {  // 定义 RecommendChunkingRequest 所使用的字段或可选类型。
  doc_id: string;  // 记录文档 ID。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ChunkingRecommendation {  // 定义 ChunkingRecommendation 所使用的字段或可选类型。
  chunking: ChunkingConfig;  // 提供 chunking 的值或类型约束。
  reason: string;  // 提供 reason 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

// 缺省 chunking 表示使用库当前预设，显式值仅影响此文档。
export interface IngestDocumentRequest {  // 定义 IngestDocumentRequest 所使用的字段或可选类型。
  doc_id: string;  // 记录文档 ID。
  chunking?: ChunkingConfig;  // 提供 chunking 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface RetrievePreviewRequest {  // 定义 RetrievePreviewRequest 所使用的字段或可选类型。
  query: string;  // 提供 query 的值或类型约束。
  kb_ids: string[];  // 提供 kb_ids 的值或类型约束。
  top_k?: number;  // 提供 top_k 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface RetrievedChunkItem {  // 定义 RetrievedChunkItem 所使用的字段或可选类型。
  parent_id: string;  // 记录引用的父块 ID。
  kb_id: string;  // 记录知识库 ID。
  doc_id: string;  // 记录文档 ID。
  file_name: string;  // 提供 file_name 的值或类型约束。
  section_path: string[];  // 记录证据原文的章节路径。
  content: string;  // 记录面向用户的正文或流片段。
  score: number;  // 提供 score 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface KnowledgeSettingsResponse {
  has_mineru_token: boolean;
  mineru_token: string | null;
  updated_at: string | null;
}

export interface UpdateKnowledgeSettingsRequest {
  mineru_token: string;
}

export type ConsoleUserStatus = 'active' | 'disabled';

export interface ConsoleUserItem {
  id: number;
  username: string;
  status: ConsoleUserStatus;
  roles: string[];
  active_sessions: number;
  created_at: string;
}

export interface SetUserStatusRequest {
  user_id: number;
  status: ConsoleUserStatus;
}

export interface RevokeUserSessionsRequest {
  user_id: number;
}

export interface RevokeSessionsResponse {
  ok: boolean;
  revoked_sessions: number;
}

export interface ManagedApiItem {
  key: string;
  method: 'GET' | 'POST';
  path: string;
  name: string;
  description: string;
  enabled: boolean;
  updated_at?: string | null;
}

export interface ToggleManagedApiRequest {
  key: string;
  enabled: boolean;
}

export interface RegistrationStatusResponse {
  registration_enabled: boolean;
}

export type AnnouncementLevel = 'info' | 'warning' | 'important';

export interface AnnouncementItem {
  id: string;
  title: string;
  content: string;
  level: AnnouncementLevel;
  published: boolean;
  created_at: string;
  updated_at: string;
}

export interface CreateAnnouncementRequest {
  title: string;
  content: string;
  level: AnnouncementLevel;
  published: boolean;
}

export interface UpdateAnnouncementRequest {
  id: string;
  title: string;
  content: string;
  level: AnnouncementLevel;
  published: boolean;
}

export interface ToggleAnnouncementRequest {
  id: string;
  published: boolean;
}

export interface DeleteAnnouncementRequest {
  id: string;
}

export interface SetUserRolesRequest {
  user_id: number;
  role_codes: string[];
}

export interface PermissionItem {
  code: string;
  group: string;
  description: string;
}

export interface RoleItem {
  code: string;
  name: string;
  description: string;
  is_system: boolean;
  permissions: string[];
  user_count: number;
  created_at: string;
}

export interface CreateRoleRequest {
  code: string;
  name: string;
  description: string;
  permissions: string[];
}

export interface UpdateRoleRequest {
  code: string;
  name: string;
  description: string;
  permissions: string[];
}

export interface DeleteRoleRequest {
  code: string;
}

export interface UpdateUserRequest {
  user_id: number;
  username: string;
  role_code: string;
  status: ConsoleUserStatus;
  password?: string | null;
}

export interface ConsoleUserItem {
  role?: string;
}

export interface SendEmailCodeRequest {
  email: string;
}

export interface SendEmailCodeResponse {
  ok: boolean;
  cooldown_seconds: number;
}

export interface RegisterRequest {
  email: string;
  email_code: string;
}

export interface UserInfo {
  email: string;
}

export interface ConsoleUserItem {
  email: string;
}

export interface UpdateUserRequest {
  email: string;
}

export interface MailAccountItem {
  id: string;
  name: string;
  smtp_host: string;
  smtp_port: number;
  use_tls: boolean;
  username: string;
  from_email: string;
  from_name: string;
  enabled: boolean;
  priority: number;
  last_used_at?: string | null;
  last_error?: string | null;
  created_at: string;
  updated_at: string;
}

export interface CreateMailAccountRequest {
  name: string;
  smtp_host: string;
  smtp_port: number;
  use_tls: boolean;
  username: string;
  password: string;
  from_email: string;
  from_name: string;
  enabled: boolean;
  priority: number;
}

export interface UpdateMailAccountRequest {
  id: string;
  name: string;
  smtp_host: string;
  smtp_port: number;
  use_tls: boolean;
  username: string;
  password?: string | null;
  from_email: string;
  from_name: string;
  enabled: boolean;
  priority: number;
}

export interface ToggleMailAccountRequest {
  id: string;
  enabled: boolean;
}

export interface DeleteMailAccountRequest {
  id: string;
}

export interface TestMailAccountRequest {
  id: string;
  to_email: string;
}
