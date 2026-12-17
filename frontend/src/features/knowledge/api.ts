// 封装上传、策略建议、入库、检索测试与个人解析凭据配置。知识库状态变化由用户级 SSE 通知。

import { useCallback } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  ChunkingRecommendation,
  CreateKnowledgeBaseRequest,
  DeleteDocumentRequest,
  DeleteKnowledgeBaseRequest,
  IngestDocumentRequest,
  KnowledgeBaseItem,
  KnowledgeDocumentItem,
  KnowledgeFeatureStatusResponse,
  KnowledgeSettingsResponse,
  OkResponse,
  RecommendChunkingRequest,
  RetrievedChunkItem,
  RetrievePreviewRequest,
  RetryDocumentRequest,
  ToggleDocumentRequest,
  UpdateKnowledgeBaseRequest,
  UpdateKnowledgeConfigRequest,
  UpdateKnowledgeSettingsRequest,
} from '@/protocol/api';
import { KNOWLEDGE_INGESTION_EVENTS } from '@/protocol/events';
import { httpGet, httpPost, httpPostForm } from '@/shared/api/http';
import type { SseFrame } from '@/shared/api/sse';
import { useReconnectingSse, type ReconnectingSseFrameContext } from '@/shared/hooks/useReconnectingSse';
import { getClientPubkeyHeaders } from '@/shared/lib/secretTransport';

export const knowledgeQueryKeys = {
  status: ['knowledge', 'status'] as const,
  list: ['knowledge', 'list'] as const,
  settings: ['knowledge', 'settings'] as const,
};

export function useKnowledgeFeatureStatus() {
  return useQuery({
    queryKey: knowledgeQueryKeys.status,
    queryFn: ({ signal }) => httpGet<KnowledgeFeatureStatusResponse>('/knowledge/status', undefined, signal),
    staleTime: 15_000,
  });
}

export function useKnowledgeBaseList(enabled = true) {
  return useQuery({
    queryKey: knowledgeQueryKeys.list,
    queryFn: ({ signal }) => httpGet<KnowledgeBaseItem[]>('/knowledge/list', undefined, signal),
    enabled,
  });
}

export function useKnowledgeIngestionEvents(enabled = true) {
  const queryClient = useQueryClient();

  const handleFrame = useCallback(
    ({ event }: SseFrame, { signal, resetBackoff }: ReconnectingSseFrameContext) => {
      if (event === KNOWLEDGE_INGESTION_EVENTS.ready || event === 'ready') {
        resetBackoff();
        return;
      }
      if (event === KNOWLEDGE_INGESTION_EVENTS.changed || event === 'document_status') {
        resetBackoff();
        const query = { queryKey: knowledgeQueryKeys.list };
        void queryClient.cancelQueries(query).then(() => {
          if (!signal.aborted) void queryClient.invalidateQueries(query);
        });
      }
    },
    [queryClient],
  );

  useReconnectingSse({
    path: '/knowledge/events',
    enabled,
    onFrame: handleFrame,
  });
}

export function useCreateKnowledgeBase() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: CreateKnowledgeBaseRequest) =>
      httpPost<CreateKnowledgeBaseRequest, KnowledgeBaseItem>('/knowledge/bases', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useUpdateKnowledgeBase() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: UpdateKnowledgeBaseRequest) =>
      httpPost<UpdateKnowledgeBaseRequest, KnowledgeBaseItem>('/knowledge/update', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useUpdateKnowledgeConfig() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: UpdateKnowledgeConfigRequest) =>
      httpPost<UpdateKnowledgeConfigRequest, KnowledgeBaseItem>('/knowledge/update-config', payload),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useDeleteKnowledgeBase() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: DeleteKnowledgeBaseRequest) =>
      httpPost<DeleteKnowledgeBaseRequest, OkResponse>('/knowledge/delete', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useUploadKnowledgeDocument() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ kbId, file }: { kbId: string; file: File }) => {
      const formData = new FormData();
      formData.append('kb_id', kbId);
      formData.append('file', file);
      return httpPostForm<KnowledgeDocumentItem>('/knowledge/document-upload', formData);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
    onError: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useToggleKnowledgeDocument() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: ToggleDocumentRequest) =>
      httpPost<ToggleDocumentRequest, KnowledgeDocumentItem>('/knowledge/document-toggle', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useRecommendDocumentChunking() {
  return useMutation({
    mutationFn: (payload: RecommendChunkingRequest) =>
      httpPost<RecommendChunkingRequest, ChunkingRecommendation>('/knowledge/document-recommend-chunking', payload),
  });
}

export function useIngestKnowledgeDocument() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: IngestDocumentRequest) =>
      httpPost<IngestDocumentRequest, KnowledgeDocumentItem>('/knowledge/document-ingest', payload),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useRetryKnowledgeDocument() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: RetryDocumentRequest) =>
      httpPost<RetryDocumentRequest, KnowledgeDocumentItem>('/knowledge/document-retry', payload),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useDeleteKnowledgeDocument() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: DeleteDocumentRequest) =>
      httpPost<DeleteDocumentRequest, OkResponse>('/knowledge/document-delete', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });
    },
  });
}

export function useRetrievePreview() {
  return useMutation({
    mutationFn: (payload: RetrievePreviewRequest) =>
      httpPost<RetrievePreviewRequest, RetrievedChunkItem[]>('/knowledge/retrieve', payload),
  });
}

export function useKnowledgeSettings(enabled = true) {
  return useQuery({
    queryKey: knowledgeQueryKeys.settings,
    enabled,
    queryFn: async ({ signal }) => {
      const headers = await getClientPubkeyHeaders();
      return httpGet<KnowledgeSettingsResponse>('/knowledge/settings', undefined, signal, headers);
    },
  });
}

export function useUpdateKnowledgeSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (payload: UpdateKnowledgeSettingsRequest) => {
      const headers = await getClientPubkeyHeaders();
      return httpPost<UpdateKnowledgeSettingsRequest, KnowledgeSettingsResponse>(
        '/knowledge/settings',
        payload,
        undefined,
        headers,
      );
    },
    onSuccess: (data) => {
      queryClient.setQueryData(knowledgeQueryKeys.settings, data);
    },
  });
}
