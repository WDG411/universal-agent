import type {
  AdminPasswordRevealResponse,
  AdminResetPasswordRequest,
  AdminRoleRecord,
  AdminSettingsResponse,
  AdminUserRecord,
  AnnouncementRecord,
  CreateAnnouncementRequest,
  CreateMailAccountRequest,
  MailAccountRecord,
  ModelCatalogItem,
  TestModelConnectionRequest,
  TestModelConnectionResponse,
  UpdateAdminSettingsRequest,
  UserModelCatalogResponse,
} from '@/protocol/console';
import { apiDelete, apiGet, apiPatch, apiPost } from '@/shared/api/http';
import { secretTransport } from '@/shared/lib/secretTransport';

function unwrapList<T>(value: unknown, ...keys: string[]): T[] {
  if (Array.isArray(value)) {
    return value as T[];
  }
  if (value && typeof value === 'object') {
    const obj = value as Record<string, unknown>;
    for (const key of keys) {
      const nested = obj[key];
      if (Array.isArray(nested)) {
        return nested as T[];
      }
    }
  }
  return [];
}

export async function fetchAdminUsers(): Promise<AdminUserRecord[]> {
  const res = await apiGet<unknown>('/api/admin/users');
  return unwrapList<AdminUserRecord>(res, 'users', 'items');
}

export async function revealUserPasswordSec02(userId: number): Promise<string> {
  const response = await apiGet<AdminPasswordRevealResponse>(
    `/api/admin/users/${userId}/password`,
    { withClientPubkey: true },
  );
  if (!response.password_envelope) {
    throw new Error('服务端未返回加密凭据信封');
  }
  return secretTransport.decryptEnvelope(response.password_envelope);
}

export function resetUserPassword(
  userId: number,
  payload: AdminResetPasswordRequest,
): Promise<void> {
  return apiPost<void>(`/api/admin/users/${userId}/reset-password`, payload);
}

export async function fetchAdminRoles(): Promise<AdminRoleRecord[]> {
  const res = await apiGet<unknown>('/api/admin/roles');
  return unwrapList<AdminRoleRecord>(res, 'roles', 'items');
}

export async function fetchModelCatalog(): Promise<ModelCatalogItem[]> {
  const res = await apiGet<unknown>('/api/admin/models');
  return unwrapList<ModelCatalogItem>(res, 'models', 'items');
}

export function toggleModelCatalogEnabled(
  modelId: string,
  enabled: boolean,
): Promise<ModelCatalogItem> {
  return apiPatch<ModelCatalogItem>(`/api/admin/models/${modelId}`, { enabled });
}

export function fetchUserModelCatalog(): Promise<UserModelCatalogResponse> {
  return apiGet<UserModelCatalogResponse>('/api/models/list');
}

export function testModelConnection(
  payload: TestModelConnectionRequest,
): Promise<TestModelConnectionResponse> {
  return apiPost<TestModelConnectionResponse>('/api/models/test-connection', payload);
}

export function createUserPlatform(payload: {
  name: string;
  provider: string;
  base_url?: string;
  api_key?: string;
}): Promise<{ ok: boolean; id: string }> {
  return apiPost<{ ok: boolean; id: string }>('/api/models/platforms/create', payload);
}

export function updateUserPlatform(payload: {
  id: string;
  name?: string;
  provider?: string;
  base_url?: string;
  api_key?: string;
}): Promise<{ ok: boolean }> {
  return apiPost<{ ok: boolean }>('/api/models/platforms/update', payload);
}

export function deleteUserPlatform(id: string): Promise<{ ok: boolean }> {
  return apiPost<{ ok: boolean }>('/api/models/platforms/delete', { id });
}

export function createUserModel(payload: {
  id?: string;
  display_name: string;
  upstream_name: string;
  platform_id: string;
  kind?: string;
  enabled?: boolean;
  temperature?: number | null;
  max_tokens?: number | null;
  disable_thinking?: boolean;
}): Promise<{ ok: boolean; id: string }> {
  return apiPost<{ ok: boolean; id: string }>('/api/models/create', payload);
}

export function updateUserModel(payload: {
  id: string;
  display_name?: string;
  upstream_name?: string;
  platform_id?: string;
  kind?: string;
  enabled?: boolean;
  temperature?: number | null;
  max_tokens?: number | null;
  disable_thinking?: boolean;
}): Promise<{ ok: boolean }> {
  return apiPost<{ ok: boolean }>('/api/models/update', payload);
}

export function deleteUserModel(id: string): Promise<{ ok: boolean }> {
  return apiPost<{ ok: boolean }>('/api/models/delete', { id });
}

export function setUserRoleBinding(payload: {
  role: string;
  model_id: string;
}): Promise<{ ok: boolean }> {
  return apiPost<{ ok: boolean }>('/api/models/set-role', payload);
}

export async function fetchAnnouncements(): Promise<AnnouncementRecord[]> {
  const res = await apiGet<unknown>('/api/admin/announcements');
  return unwrapList<AnnouncementRecord>(res, 'announcements', 'items');
}

export function createAnnouncement(
  payload: CreateAnnouncementRequest,
): Promise<AnnouncementRecord> {
  return apiPost<AnnouncementRecord>('/api/admin/announcements', payload);
}

export function toggleAnnouncementPublished(
  announcementId: string,
  published: boolean,
): Promise<AnnouncementRecord> {
  return apiPatch<AnnouncementRecord>(`/api/admin/announcements/${announcementId}`, {
    published,
  });
}

export function deleteAnnouncement(announcementId: string): Promise<void> {
  return apiDelete<void>(`/api/admin/announcements/${announcementId}`);
}

export function fetchAdminSettings(): Promise<AdminSettingsResponse> {
  return apiGet<AdminSettingsResponse>('/api/admin/settings');
}

export function updateAdminSettings(
  payload: UpdateAdminSettingsRequest,
): Promise<AdminSettingsResponse> {
  return apiPatch<AdminSettingsResponse>('/api/admin/settings', payload);
}

export async function fetchMailAccounts(): Promise<MailAccountRecord[]> {
  const res = await apiGet<unknown>('/api/admin/mail-accounts');
  return unwrapList<MailAccountRecord>(res, 'accounts', 'mail_accounts', 'items');
}

export function createMailAccount(
  payload: CreateMailAccountRequest,
): Promise<MailAccountRecord> {
  return apiPost<MailAccountRecord>('/api/admin/mail-accounts', payload);
}
