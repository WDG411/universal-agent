import type {
  AdminPasswordRevealResponse,
  AdminResetPasswordRequest,
  AdminRoleRecord,
  AdminUserRecord,
  AnnouncementRecord,
  CreateAnnouncementRequest,
  ModelCatalogItem,
  UserModelCatalogResponse,
} from '@/protocol/console';
import { apiGet, apiPatch, apiPost } from '@/shared/api/http';
import { secretTransport } from '@/shared/lib/secretTransport';

function unwrapList<T>(value: unknown, key: string): T[] {
  if (Array.isArray(value)) {
    return value as T[];
  }
  if (value && typeof value === 'object') {
    const nested = (value as Record<string, unknown>)[key];
    if (Array.isArray(nested)) {
      return nested as T[];
    }
  }
  return [];
}

export async function fetchAdminUsers(): Promise<AdminUserRecord[]> {
  const res = await apiGet<unknown>('/api/admin/users');
  return unwrapList<AdminUserRecord>(res, 'users');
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
  return unwrapList<AdminRoleRecord>(res, 'roles');
}

export async function fetchModelCatalog(): Promise<ModelCatalogItem[]> {
  const res = await apiGet<unknown>('/api/admin/models');
  return unwrapList<ModelCatalogItem>(res, 'models');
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
  return unwrapList<AnnouncementRecord>(res, 'announcements');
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
