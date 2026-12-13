import type {
  HybridSearchRequest,
  HybridSearchResponse,
  KnowledgeBase,
  KnowledgeDocument,
} from '@/protocol/knowledge';
import { apiDelete, apiGet, apiPost } from '@/shared/api/http';

export function fetchKnowledgeBases(): Promise<KnowledgeBase[]> {
  return apiGet<KnowledgeBase[]>('/api/knowledge/bases');
}

export function fetchKnowledgeDocuments(kbId: string): Promise<KnowledgeDocument[]> {
  return apiGet<KnowledgeDocument[]>(`/api/knowledge/bases/${kbId}/documents`);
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
