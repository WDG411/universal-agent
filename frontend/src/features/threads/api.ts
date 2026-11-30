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

export function useThreadState(threadId: string | undefined, agentId: string) {
  return useQuery({
    queryKey: [...threadQueryKeys.state(threadId ?? ''), agentId],
    queryFn: () =>
      httpGet<ThreadStateResponse>('/chat-thread/state', {
        thread_id: threadId,
        agent_id: agentId,
      }),
    enabled: Boolean(threadId && agentId),
  });
}
