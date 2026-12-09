// 封装上传、策略建议、入库、检索测试与个人解析凭据配置。知识库状态变化由用户级 SSE 通知。

import { useEffect } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  ChunkingRecommendation,
  CreateKnowledgeBaseRequest,
  DeleteDocumentRequest,
  DeleteKnowledgeBaseRequest,
  IngestDocumentRequest,
  KnowledgeBaseItem,
  KnowledgeDocumentItem,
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
import { ApiError, httpGet, httpPost, httpPostForm } from '@/shared/api/http';
import { SessionChangedError } from '@/shared/api/token';
import { getSseStream } from '@/shared/api/sse';
import { decryptTransportSecret, getClientPubkeyHeaders } from '@/shared/lib/secretTransport';

export const knowledgeQueryKeys = {
  list: ['knowledge', 'list'] as const,
  settings: ['knowledge', 'settings'] as const,
};

async function decryptKnowledgeSettings(data: KnowledgeSettingsResponse): Promise<KnowledgeSettingsResponse> {
  return {
    ...data,
    mineru_token: await decryptTransportSecret(data.mineru_token),
  };
}

export function useKnowledgeBaseList() {
  return useQuery({
    queryKey: knowledgeQueryKeys.list,
    queryFn: ({ signal }) => httpGet<KnowledgeBaseItem[]>('/knowledge/list', undefined, signal),
  });
}

export function useKnowledgeIngestionEvents() {
  const queryClient = useQueryClient();

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    let retry = 1000;
    let timer: ReturnType<typeof setTimeout>;

    async function connect() {
      try {
        await getSseStream('/knowledge/events', signal, (event) => {
          if (event === KNOWLEDGE_INGESTION_EVENTS.ready || event === KNOWLEDGE_INGESTION_EVENTS.changed) {
            retry = 1000;
            const query = { queryKey: knowledgeQueryKeys.list };
            void queryClient.cancelQueries(query).then(() => {
              if (!signal.aborted) void queryClient.invalidateQueries(query);
            });
          }
        });
      } catch (error) {
        if (error instanceof SessionChangedError || (error instanceof ApiError && error.status === 401)) return;
      }
      if (signal.aborted) return;
      timer = setTimeout(() => void connect(), retry);
      retry = Math.min(retry * 2, 30_000);
    }

    void connect();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [queryClient]);
}

export function useCreateKnowledgeBase() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: CreateKnowledgeBaseRequest) =>
      httpPost<CreateKnowledgeBaseRequest, KnowledgeBaseItem>('/knowledge/create', payload),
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

export function useKnowledgeSettings() {
  return useQuery({
    queryKey: knowledgeQueryKeys.settings,
    queryFn: async ({ signal }) => {
      const headers = await getClientPubkeyHeaders();
      const data = await httpGet<KnowledgeSettingsResponse>('/knowledge/settings', undefined, signal, headers);
      return decryptKnowledgeSettings(data);
    },
  });
}

export function useUpdateKnowledgeSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (payload: UpdateKnowledgeSettingsRequest) => {
      const headers = await getClientPubkeyHeaders();
      const data = await httpPost<UpdateKnowledgeSettingsRequest, KnowledgeSettingsResponse>(
        '/knowledge/settings',
        payload,
        undefined,
        headers,
      );
      return decryptKnowledgeSettings(data);
    },
    onSuccess: (data) => {
      queryClient.setQueryData(knowledgeQueryKeys.settings, data);
    },
  });
}
