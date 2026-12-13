import type {
  CreateKnowledgeBaseRequest,
  HybridSearchRequest,
  HybridSearchResponse,
  KnowledgeBase,
  KnowledgeDocument,
  KnowledgeSettingsResponse,
  UpdateKnowledgeSettingsRequest,
} from '@/protocol/knowledge';
import { apiDelete, apiGet, apiPost } from '@/shared/api/http';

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

export async function fetchKnowledgeBases(): Promise<KnowledgeBase[]> {
  const res = await apiGet<unknown>('/api/knowledge/bases');
  return unwrapList<KnowledgeBase>(res, 'items', 'bases');
}

export function createKnowledgeBase(
  payload: CreateKnowledgeBaseRequest,
): Promise<KnowledgeBase> {
  return apiPost<KnowledgeBase>('/api/knowledge/bases', payload);
}

export function deleteKnowledgeBase(kbId: string): Promise<void> {
  return apiDelete<void>(`/api/knowledge/bases/${kbId}`);
}

export async function fetchKnowledgeDocuments(kbId: string): Promise<KnowledgeDocument[]> {
  const res = await apiGet<unknown>(`/api/knowledge/bases/${kbId}/documents`);
  return unwrapList<KnowledgeDocument>(res, 'documents', 'items');
}

export function deleteKnowledgeDocument(kbId: string, docId: string): Promise<void> {
  return apiDelete<void>(`/api/knowledge/bases/${kbId}/documents/${docId}`);
}

export function runHybridSearch(
  payload: HybridSearchRequest,
): Promise<HybridSearchResponse> {
  return apiPost<HybridSearchResponse>(
    `/api/knowledge/bases/${payload.kb_id}/search`,
    {
      query: payload.query,
      top_k: payload.top_k ?? 8,
      alpha: payload.alpha ?? 0.65,
    },
  );
}

export function fetchKnowledgeSettings(): Promise<KnowledgeSettingsResponse> {
  return apiGet<KnowledgeSettingsResponse>('/api/knowledge/settings', {
    withClientPubkey: true,
  });
}

export function updateKnowledgeSettings(
  payload: UpdateKnowledgeSettingsRequest,
): Promise<KnowledgeSettingsResponse> {
  return apiPost<KnowledgeSettingsResponse>('/api/knowledge/settings', payload, {
    withClientPubkey: true,
  });
}
