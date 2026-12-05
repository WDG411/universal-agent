// 封装上传、策略建议、入库和检索测试。知识库状态变化由用户级 SSE 通知。

import { useEffect } from 'react';  // 使用 React 的状态和生命周期能力。
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';  // 管理服务端数据缓存、查询和变更。
import type {  // 导入下方列出的共享依赖。
  ChunkingRecommendation,  // 补全当前数据结构或表达式的这一项。
  CreateKnowledgeBaseRequest,  // 补全当前数据结构或表达式的这一项。
  DeleteDocumentRequest,  // 补全当前数据结构或表达式的这一项。
  DeleteKnowledgeBaseRequest,  // 补全当前数据结构或表达式的这一项。
  IngestDocumentRequest,  // 补全当前数据结构或表达式的这一项。
  KnowledgeBaseItem,  // 补全当前数据结构或表达式的这一项。
  KnowledgeDocumentItem,
  KnowledgeSettingsResponse,  // 补全当前数据结构或表达式的这一项。
  OkResponse,  // 补全当前数据结构或表达式的这一项。
  RecommendChunkingRequest,  // 补全当前数据结构或表达式的这一项。
  RetrievedChunkItem,  // 补全当前数据结构或表达式的这一项。
  RetrievePreviewRequest,  // 补全当前数据结构或表达式的这一项。
  RetryDocumentRequest,  // 补全当前数据结构或表达式的这一项。
  ToggleDocumentRequest,  // 补全当前数据结构或表达式的这一项。
  UpdateKnowledgeBaseRequest,
  UpdateKnowledgeConfigRequest,
  UpdateKnowledgeSettingsRequest,  // 补全当前数据结构或表达式的这一项。
} from '@/protocol/api';  // 使用这段固定文本、标签或类名。
import { KNOWLEDGE_INGESTION_EVENTS } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { ApiError, httpGet, httpPost, httpPostForm } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { getSseStream } from '@/shared/api/sse';  // 引入 @/shared/api/sse 提供的能力。

export const knowledgeQueryKeys = {  // 补全当前数据结构或表达式的这一项。
  list: ['knowledge', 'list'] as const,
  settings: ['knowledge', 'settings'] as const,  // 提供 list 的值或类型约束。
};  // 结束或衔接当前声明、表达式或组件参数。

export function useKnowledgeBaseList() {  // 声明 useKnowledgeBaseList 的调用入口及其输入约定。
  return useQuery({  // 以当前分支的结果结束本步骤。
    queryKey: knowledgeQueryKeys.list,  // 记录以稳定键组织服务端缓存。
    queryFn: ({ signal }) => httpGet<KnowledgeBaseItem[]>('/knowledge/list', undefined, signal),  // 记录执行获取最新数据的请求。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 断开按退避重连。收到通知时取消已过期的并行查询，再用数据库快照更新列表。
export function useKnowledgeIngestionEvents() {  // 声明 useKnowledgeIngestionEvents 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。

  useEffect(() => {  // 执行 useEffect，更新或消费当前数据。
    const controller = new AbortController();  // 计算或保存 controller。
    const { signal } = controller;  // 补全当前数据结构或表达式的这一项。
    let retry = 1000;  // 计算或保存约束临时失败后的重试行为。
    let timer: ReturnType<typeof setTimeout>;  // 补全当前数据结构或表达式的这一项。

    async function connect() {  // 声明 connect 的调用入口及其输入约定。
      try {  // 执行可能失败的操作并进入相应清理或恢复分支。
        await getSseStream('/knowledge/events', signal, (event) => {  // 等待此异步操作完成再继续。
          if (event === KNOWLEDGE_INGESTION_EVENTS.ready || event === KNOWLEDGE_INGESTION_EVENTS.changed) {  // 仅在当前条件满足时执行后续逻辑。
            retry = 1000;  // 设置约束临时失败后的重试行为。
            const query = { queryKey: knowledgeQueryKeys.list };  // 计算或保存 query。
            void queryClient.cancelQueries(query).then(() => {  // 补全当前数据结构或表达式的这一项。
              if (!signal.aborted) void queryClient.invalidateQueries(query);  // 仅在当前条件满足时执行后续逻辑。
            });  // 结束或衔接当前声明、表达式或组件参数。
          }  // 结束或衔接当前声明、表达式或组件参数。
        });  // 结束或衔接当前声明、表达式或组件参数。
      } catch (error) {  // 捕获请求或解析失败并提供界面反馈。
        if (error instanceof ApiError && error.status === 401) return;  // 仅在当前条件满足时执行后续逻辑。
      }  // 结束或衔接当前声明、表达式或组件参数。
      if (signal.aborted) return;  // 仅在当前条件满足时执行后续逻辑。
      timer = setTimeout(() => void connect(), retry);  // 提供 timer 的值或类型约束。
      retry = Math.min(retry * 2, 30_000);  // 设置约束临时失败后的重试行为。
    }  // 结束或衔接当前声明、表达式或组件参数。

    void connect();  // 补全当前数据结构或表达式的这一项。
    return () => {  // 以当前分支的结果结束本步骤。
      controller.abort();  // 执行 controller.abort，更新或消费当前数据。
      clearTimeout(timer);  // 执行 clearTimeout，更新或消费当前数据。
    };  // 结束或衔接当前声明、表达式或组件参数。
  }, [queryClient]);  // 补全当前数据结构或表达式的这一项。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useCreateKnowledgeBase() {  // 声明 useCreateKnowledgeBase 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: CreateKnowledgeBaseRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<CreateKnowledgeBaseRequest, KnowledgeBaseItem>('/knowledge/create', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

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

export function useUpdateKnowledgeConfig() {  // 声明 useUpdateKnowledgeConfig 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: UpdateKnowledgeConfigRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<UpdateKnowledgeConfigRequest, KnowledgeBaseItem>('/knowledge/update-config', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: async () => {  // 记录在请求成功后更新界面或缓存。
      await queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 等待此异步操作完成再继续。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useDeleteKnowledgeBase() {  // 声明 useDeleteKnowledgeBase 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: DeleteKnowledgeBaseRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<DeleteKnowledgeBaseRequest, OkResponse>('/knowledge/delete', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 成功仅表示原文件已保存并可继续配置。
export function useUploadKnowledgeDocument() {  // 声明 useUploadKnowledgeDocument 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: ({ kbId, file }: { kbId: string; file: File }) => {  // 提供 mutationFn 的值或类型约束。
      const formData = new FormData();  // 计算或保存 formData。
      formData.append('kb_id', kbId);  // 执行 formData.append，更新或消费当前数据。
      formData.append('file', file);  // 执行 formData.append，更新或消费当前数据。
      return httpPostForm<KnowledgeDocumentItem>('/knowledge/document-upload', formData);  // 以当前分支的结果结束本步骤。
    },  // 结束或衔接当前声明、表达式或组件参数。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
    onError: () => {  // 记录在失败时输出可恢复的提示。
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useToggleKnowledgeDocument() {  // 声明 useToggleKnowledgeDocument 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: ToggleDocumentRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<ToggleDocumentRequest, KnowledgeDocumentItem>('/knowledge/document-toggle', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 使用只读建议接口生成分块参数，供用户自行采纳。
export function useRecommendDocumentChunking() {  // 声明 useRecommendDocumentChunking 的调用入口及其输入约定。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: RecommendChunkingRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<RecommendChunkingRequest, ChunkingRecommendation>('/knowledge/document-recommend-chunking', payload),  // 补全当前数据结构或表达式的这一项。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 将选定方案交给后台，并同步列表上的排队状态。
export function useIngestKnowledgeDocument() {  // 声明 useIngestKnowledgeDocument 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: IngestDocumentRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<IngestDocumentRequest, KnowledgeDocumentItem>('/knowledge/document-ingest', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: async () => {  // 记录在请求成功后更新界面或缓存。
      await queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 等待此异步操作完成再继续。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useRetryKnowledgeDocument() {  // 声明 useRetryKnowledgeDocument 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: RetryDocumentRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<RetryDocumentRequest, KnowledgeDocumentItem>('/knowledge/document-retry', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: async () => {  // 记录在请求成功后更新界面或缓存。
      await queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 等待此异步操作完成再继续。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useDeleteKnowledgeDocument() {  // 声明 useDeleteKnowledgeDocument 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: DeleteDocumentRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<DeleteDocumentRequest, OkResponse>('/knowledge/document-delete', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: knowledgeQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useRetrievePreview() {  // 声明 useRetrievePreview 的调用入口及其输入约定。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: RetrievePreviewRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<RetrievePreviewRequest, RetrievedChunkItem[]>('/knowledge/retrieve', payload),  // 补全当前数据结构或表达式的这一项。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useKnowledgeSettings() {
  return useQuery({
    queryKey: knowledgeQueryKeys.settings,
    queryFn: ({ signal }) => httpGet<KnowledgeSettingsResponse>('/knowledge/settings', undefined, signal),
  });
}

export function useUpdateKnowledgeSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: UpdateKnowledgeSettingsRequest) =>
      httpPost<UpdateKnowledgeSettingsRequest, KnowledgeSettingsResponse>('/knowledge/settings', payload),
    onSuccess: (data) => {
      queryClient.setQueryData(knowledgeQueryKeys.settings, data);
    },
  });
}
