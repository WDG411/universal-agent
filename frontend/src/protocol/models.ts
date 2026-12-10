// 模型目录、平台接入、角色绑定与额度视图相关 HTTP DTO。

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

export interface BailianPlatformQuotasResponse {
  ok: boolean;
  platform_id: string;
  models: BailianModelQuotaView[];
}

export interface ImportBailianResponse {
  ok: boolean;
  added_models: number;
}

export interface ModelSaveResponse {
  ok: boolean;
  reindex_documents?: number;
}

export interface ClearLocalVoiceProfilesResponse {
  ok: boolean;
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
