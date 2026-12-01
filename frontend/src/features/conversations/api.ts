// 封装会话列表、历史、诊断快照与写操作。按查询键更新需要刷新的具体范围。

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  ChatThreadItem,
  CreateThreadRequest,
  DeleteThreadRequest,
  OkResponse,
  RenameThreadRequest,
  ThreadMessagesResponse,
  ThreadStateResponse,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

// 会话列表、消息和图快照分别缓存，精确失效可减少无关业务请求。
export const threadQueryKeys = {
  list: ['threads', 'list'] as const,
  messages: (threadId: string) => ['threads', 'messages', threadId] as const,
  state: (threadId: string) => ['threads', 'state', threadId] as const,
};

export function useThreadList() {
  return useQuery({
    queryKey: threadQueryKeys.list,
    queryFn: () => httpGet<ChatThreadItem[]>('/chat-thread/list'),
  });
}

export function useCreateThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: CreateThreadRequest = {}) =>
      httpPost<CreateThreadRequest, ChatThreadItem>('/chat-thread/create', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

export function useRenameThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: RenameThreadRequest) =>
      httpPost<RenameThreadRequest, ChatThreadItem>('/chat-thread/rename', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

export function useDeleteThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: DeleteThreadRequest) =>
      httpPost<DeleteThreadRequest, OkResponse>('/chat-thread/delete', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

// 服务端历史包含尚待人工响应的中断，刷新后可直接恢复界面。
export function useThreadMessages(threadId: string | undefined, agentId: string) {
  return useQuery({
    queryKey: [...threadQueryKeys.messages(threadId ?? ''), agentId],
    queryFn: () =>
      httpGet<ThreadMessagesResponse>('/chat-thread/messages', {
        thread_id: threadId,
        agent_id: agentId,
      }),
    enabled: Boolean(threadId && agentId),
  });
}

// 诊断快照和用户历史独立读取。
export function useThreadState(threadId: string | undefined, agentId: string, enabled: boolean) {
  return useQuery({
    queryKey: [...threadQueryKeys.state(threadId ?? ''), agentId],
    queryFn: () =>
      httpGet<ThreadStateResponse>('/chat-thread/state', {
        thread_id: threadId,
        agent_id: agentId,
      }),
    enabled: enabled && Boolean(threadId && agentId),
  });
}
