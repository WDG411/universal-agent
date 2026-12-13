import type {
  AdminPasswordRevealResponse,
  AdminResetPasswordRequest,
  AdminRoleRecord,
  AdminUserRecord,
  AnnouncementRecord,
  CreateAnnouncementRequest,
  ModelCatalogItem,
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
