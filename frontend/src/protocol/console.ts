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
