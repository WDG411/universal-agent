// 封装会话列表、历史、诊断快照与写操作。按查询键更新需要刷新的具体范围。

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import type {
  ChatThreadItem,
  CreateThreadRequest,
  DeleteThreadRequest,
  OkResponse,
  PinThreadRequest,
  RenameThreadRequest,
  ThreadMessagesResponse,
  ThreadStateResponse,
} from '@/protocol/api';
import { useInspectorStore } from '@/features/diagnostics/store';
import { httpGet, httpPost } from '@/shared/api/http';
import { useKnowledgeStore } from './runtime/attachments';
import { useChatStore } from './runtime/store';

// 会话列表、消息和图快照分别缓存，精确失效可减少无关业务请求。
export const threadQueryKeys = {
  list: ['threads', 'list'] as const,
  messages: (threadId: string) => ['threads', 'messages', threadId] as const,
  state: (threadId: string) => ['threads', 'state', threadId] as const,
};

export function useThreadList() {
  return useQuery({
    queryKey: threadQueryKeys.list,
    queryFn: ({ signal }) => httpGet<ChatThreadItem[]>('/chat-thread/list', undefined, signal),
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

export function usePinThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: PinThreadRequest) =>
      httpPost<PinThreadRequest, ChatThreadItem>('/chat-thread/pin', payload),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

// 乐观删除：removeThread 内部已中止并清理在途流，此处避免重复调用 abortThread。
export function useDeleteThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: DeleteThreadRequest) =>
      httpPost<DeleteThreadRequest, OkResponse>('/chat-thread/delete', payload),
    onMutate: async (payload) => {
      useChatStore.getState().removeThread(payload.thread_id);
      useInspectorStore.getState().removeThread(payload.thread_id);
      useKnowledgeStore.getState().removeThread(payload.thread_id);
      await queryClient.cancelQueries({ queryKey: threadQueryKeys.list });
      const previous = queryClient.getQueryData<ChatThreadItem[]>(threadQueryKeys.list);
      queryClient.setQueryData<ChatThreadItem[]>(
        threadQueryKeys.list,
        (old) => (old ? old.filter((item) => item.thread_id !== payload.thread_id) : old),
      );
      queryClient.removeQueries({ queryKey: threadQueryKeys.messages(payload.thread_id) });
      queryClient.removeQueries({ queryKey: threadQueryKeys.state(payload.thread_id) });
      return { previous };
    },
    onError: (error, _payload, context) => {
      if (context?.previous) {
        queryClient.setQueryData(threadQueryKeys.list, context.previous);
      }
      toast.error(error instanceof Error ? error.message : '删除会话失败');
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

// 历史包含未决 HITL，键只依赖稳定的会话 ID。
export function useThreadMessages(threadId: string | undefined) {
  return useQuery({
    queryKey: threadQueryKeys.messages(threadId ?? ''),
    queryFn: ({ signal }) => httpGet<ThreadMessagesResponse>('/chat-thread/messages', { thread_id: threadId }, signal),
    enabled: Boolean(threadId),
  });
}

// 诊断快照只在诊断面板打开时读取，不跟随正文请求。
export function useThreadState(threadId: string | undefined, enabled: boolean) {
  return useQuery({
    queryKey: threadQueryKeys.state(threadId ?? ''),
    queryFn: ({ signal }) => httpGet<ThreadStateResponse>('/chat-thread/state', { thread_id: threadId }, signal),
    enabled: Boolean(threadId && enabled),
  });
}
