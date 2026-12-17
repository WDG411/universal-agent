// 系统管理控制台 HTTP DTO（用户治理、RBAC 角色权限、受控接口、系统提示词、系统公告与发信邮箱池）。

export type ConsoleUserStatus = 'active' | 'disabled';

export interface ConsoleUserItem {
  id: number;
  username: string;
  email: string;
  password?: string | null;
  status: ConsoleUserStatus;
  role?: string;
  roles: string[];
  active_sessions: number;
  created_at: string;
}

export interface UpdateUserRequest {
  user_id: number;
  username: string;
  email: string;
  role_code: string;
  status: ConsoleUserStatus;
  password?: string | null;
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

export interface DeleteUserRequest {
  user_id: number;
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

export interface ManagedApiItem {
  key: string;
  method: 'GET' | 'POST' | 'ALL';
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

export type SystemPromptRole =
  | 'router'
  | 'chitchat'
  | 'normal'
  | 'voice'
  | 'auto_title'
  | 'reviewer'
  | 'document_repair'
  | 'pstn_outbound'
  | 'pstn_protocol'
  | 'pstn_opening_generator';

export interface SystemPromptItem {
  key: string;
  name: string;
  role: SystemPromptRole;
  description: string;
  content: string;
  default_content: string;
  is_customized: boolean;
  allow_empty: boolean;
  updated_at?: string | null;
}

export interface UpdateSystemPromptRequest {
  key: string;
  content: string;
}

export interface ResetSystemPromptRequest {
  key: string;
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

export interface MailAccountItem {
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

export interface TtsEngineOption {
  id: string;
  label: string;
  available: boolean;
}

export interface TtsLiveHealth {
  status: string;
  loaded: boolean;
  engine?: string | null;
  model?: string | null;
  sample_rate: number;
  native_sample_rate: number;
  speakers: string[];
  error?: string | null;
}

export interface TtsEnginesResponse {
  active_engine: string;
  service_active?: boolean;
  engines: TtsEngineOption[];
  live: TtsLiveHealth;
}

export interface SwitchTtsEngineRequest {
  engine: string;
}

export interface SwitchTtsEngineResponse {
  accepted: boolean;
  engine: string;
  message: string;
}

export interface TtsPowerRequest {
  action: 'start' | 'stop';
}

export interface TtsPowerResponse {
  accepted: boolean;
  action: 'start' | 'stop';
  service_active: boolean;
  message: string;
}
