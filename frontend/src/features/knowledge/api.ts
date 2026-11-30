import { useEffect } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  CreateKnowledgeBaseRequest,
  DeleteDocumentRequest,
  DeleteKnowledgeBaseRequest,
  KnowledgeBaseItem,
  KnowledgeDocumentItem,
  OkResponse,
  RetrievedChunkItem,
  RetrievePreviewRequest,
  RetryDocumentRequest,
  ToggleDocumentRequest,
  UpdateKnowledgeConfigRequest,
} from '@/protocol/api';
import { KNOWLEDGE_INGESTION_EVENTS } from '@/protocol/events';
import { ApiError, httpGet, httpPost, httpPostForm } from '@/shared/api/http';
import { getSseStream } from '@/shared/api/sse';

export const knowledgeQueryKeys = {
  list: ['knowledge', 'list'] as const,
};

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
        if (error instanceof ApiError && error.status === 401) return;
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
      return httpPostForm<KnowledgeDocumentItem>('/knowledge/upload', formData);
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
