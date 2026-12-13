// 封装会话列表、历史、诊断快照与写操作。按查询键更新需要刷新的具体范围。

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import type {
  ChatThreadItem,
  CreateThreadRequest,
  DeleteThreadRequest,
  MessageItem,
  OkResponse,
  PinThreadRequest,
  RenameThreadRequest,
  ThreadMessagesResponse,
  ThreadStateResponse,
} from '@/protocol/api';
import { useInspectorStore } from '@/features/diagnostics/store';
import { ApiError, httpGet, httpPost } from '@/shared/api/http';
import { useKnowledgeStore } from './runtime/attachments';
import { useChatStore } from './runtime/store';

type RawThreadItem = Partial<ChatThreadItem> & {
  id?: string;
  pinned?: boolean;
};

type RawMessageItem = Partial<MessageItem> & {
  id?: string;
  role?: 'user' | 'assistant';
  content?: string;
};

function normalizeThread(raw: RawThreadItem): ChatThreadItem {
  return {
    thread_id: raw.thread_id ?? raw.id ?? '',
    title: raw.title ?? '新对话',
    is_pinned: raw.is_pinned ?? raw.pinned ?? false,
    pinned_at: raw.pinned_at ?? null,
    created_at: raw.created_at ?? new Date().toISOString(),
    updated_at: raw.updated_at ?? new Date().toISOString(),
  };
}

function normalizeMessage(raw: RawMessageItem): MessageItem {
  return {
    id: raw.id ?? '',
    role: raw.role === 'user' ? 'user' : 'assistant',
    content: raw.content ?? '',
    reasoning: raw.reasoning ?? null,
    tool_calls: Array.isArray(raw.tool_calls) ? raw.tool_calls : [],
    progress: Array.isArray(raw.progress) ? raw.progress : undefined,
    compliance_violation: raw.compliance_violation ?? null,
    duration_ms: raw.duration_ms ?? null,
  };
}

// 会话列表、消息和图快照分别缓存，精确失效可减少无关业务请求。
export const threadQueryKeys = {
  list: ['threads', 'list'] as const,
  messages: (threadId: string) => ['threads', 'messages', threadId] as const,
  state: (threadId: string) => ['threads', 'state', threadId] as const,
};

export function useThreadList() {
  return useQuery({
    queryKey: threadQueryKeys.list,
    queryFn: async ({ signal }) => {
      const res = await httpGet<RawThreadItem[] | { threads?: RawThreadItem[] }>('/chat-thread/list', undefined, signal);
      const list = Array.isArray(res) ? res : Array.isArray(res?.threads) ? res.threads : [];
      return list.map(normalizeThread);
    },
  });
}

export function useCreateThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (payload: CreateThreadRequest = {}) => {
      const raw = await httpPost<CreateThreadRequest, RawThreadItem>('/chat-thread/create', payload);
      return normalizeThread(raw);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

export function useRenameThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (payload: RenameThreadRequest) => {
      const raw = await httpPost<RenameThreadRequest, RawThreadItem>('/chat-thread/rename', payload);
      return normalizeThread(raw);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
    },
  });
}

export function usePinThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (payload: PinThreadRequest) => {
      const raw = await httpPost<PinThreadRequest, RawThreadItem>('/chat-thread/pin', payload);
      return normalizeThread(raw);
    },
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
    queryFn: async ({ signal }): Promise<ThreadMessagesResponse> => {
      const res = await httpGet<ThreadMessagesResponse | RawMessageItem[]>(
        '/chat-thread/messages',
        { thread_id: threadId },
        signal,
      );
      if (Array.isArray(res)) {
        return {
          thread_id: threadId ?? '',
          messages: res.map(normalizeMessage),
          pending_interrupt: null,
        };
      }
      return {
        thread_id: res.thread_id ?? threadId ?? '',
        messages: Array.isArray(res.messages) ? res.messages.map(normalizeMessage) : [],
        pending_interrupt: res.pending_interrupt ?? null,
      };
    },
    enabled: Boolean(threadId),
  });
}

// 诊断快照只在诊断面板打开时读取，不跟随正文请求。
export function useThreadState(threadId: string | undefined, enabled: boolean) {
  return useQuery({
    queryKey: threadQueryKeys.state(threadId ?? ''),
    queryFn: async ({ signal }): Promise<ThreadStateResponse> => {
      try {
        return await httpGet<ThreadStateResponse>('/chat-thread/state', { thread_id: threadId }, signal);
      } catch (error) {
        if (error instanceof ApiError && error.status === 404) {
          return {
            thread_id: threadId ?? '',
            next_nodes: [],
            checkpoint_id: null,
            values: {},
          };
        }
        throw error;
      }
    },
    enabled: Boolean(threadId && enabled),
  });
}
