import type { UserRole } from './auth';

export interface AdminUserRecord {
  id: number;
  username: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active: boolean;
  password_key_version: string;
  created_at: string;
  last_login_at: string | null;
}

export interface AdminPasswordRevealResponse {
  user_id: number;
  password_envelope: string | null;
  key_version: string;
}

export interface AdminResetPasswordRequest {
  new_password: string;
}

export interface AdminRoleRecord {
  role: UserRole;
  display_name: string;
  description: string;
  permissions: string[];
  member_count: number;
}

export interface ModelCatalogItem {
  id: string;
  name: string;
  provider: string;
  is_free: boolean;
  enabled: boolean;
  context_window: number;
  supports_voice: boolean;
  updated_at: string;
}

export interface ModelProviderSpec {
  name: string;
  label: string;
  kinds: string[];
  requires_api_key: boolean;
  default_base_url: string;
}

export interface UserPlatformRecord {
  id: string;
  name: string;
  provider: string;
  base_url: string | null;
  has_api_key: boolean;
}

export interface UserModelRecord {
  id: string;
  display_name: string;
  upstream_name: string;
  platform_id: string | null;
  platform_name: string | null;
  provider: string;
  kind: string;
  enabled: boolean;
  temperature: number | null;
  max_tokens: number | null;
  disable_thinking: boolean;
  dimensions: number | null;
}

export interface UserRoleBindingRecord {
  role: string;
  label: string;
  kind: string;
  group: string;
  model_id: string;
}

export interface UserModelCatalogResponse {
  can_manage: boolean;
  platforms: UserPlatformRecord[];
  models: UserModelRecord[];
  providers: ModelProviderSpec[];
  roles: UserRoleBindingRecord[];
}

export interface TestModelConnectionRequest {
  platform_id: string;
  upstream_name?: string;
}

export interface TestModelConnectionResponse {
  ok: boolean;
  latency_ms?: number;
  upstream_status?: number;
  message?: string;
  error_code?: string;
}

export interface AnnouncementRecord {
  id: string;
  title: string;
  content: string;
  level: 'info' | 'warning' | 'maintenance';
  published: boolean;
  created_at: string;
  updated_at: string;
}

export interface CreateAnnouncementRequest {
  title: string;
  content: string;
  level: 'info' | 'warning' | 'maintenance';
  published: boolean;
}

export interface AdminSettingsResponse {
  registration_enabled: boolean;
  updated_at?: string | null;
}

export interface UpdateAdminSettingsRequest {
  registration_enabled: boolean;
}

export interface MailAccountRecord {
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
  created_at?: string;
}

export interface CreateMailAccountRequest {
  name: string;
  smtp_host: string;
  smtp_port: number;
  use_tls: boolean;
  username: string;
  password: string;
  from_email: string;
  from_name?: string;
  enabled?: boolean;
  priority?: number;
}
