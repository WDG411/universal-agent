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

export function fetchAdminUsers(): Promise<AdminUserRecord[]> {
  return apiGet<AdminUserRecord[]>('/api/v2/admin/users');
}

export async function revealUserPasswordSec02(userId: number): Promise<string> {
  const response = await apiGet<AdminPasswordRevealResponse>(
    `/api/v2/admin/users/${userId}/password`,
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
  return apiPost<void>(`/api/v2/admin/users/${userId}/reset-password`, payload);
}

export function fetchAdminRoles(): Promise<AdminRoleRecord[]> {
  return apiGet<AdminRoleRecord[]>('/api/v2/admin/roles');
}

export function fetchModelCatalog(): Promise<ModelCatalogItem[]> {
  return apiGet<ModelCatalogItem[]>('/api/v2/admin/models');
}

export function toggleModelCatalogEnabled(
  modelId: string,
  enabled: boolean,
): Promise<ModelCatalogItem> {
  return apiPatch<ModelCatalogItem>(`/api/v2/admin/models/${modelId}`, { enabled });
}

export function fetchAnnouncements(): Promise<AnnouncementRecord[]> {
  return apiGet<AnnouncementRecord[]>('/api/v2/admin/announcements');
}

export function createAnnouncement(
  payload: CreateAnnouncementRequest,
): Promise<AnnouncementRecord> {
  return apiPost<AnnouncementRecord>('/api/v2/admin/announcements', payload);
}

export function toggleAnnouncementPublished(
  announcementId: string,
  published: boolean,
): Promise<AnnouncementRecord> {
  return apiPatch<AnnouncementRecord>(`/api/v2/admin/announcements/${announcementId}`, {
    published,
  });
}
