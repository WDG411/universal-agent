// 封装会话列表、历史、诊断快照与写操作。按查询键更新需要刷新的具体范围。

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';  // 管理服务端数据缓存、查询和变更。
import { toast } from 'sonner';
import type {  // 导入下方列出的共享依赖。
  ChatThreadItem,  // 补全当前数据结构或表达式的这一项。
  CreateThreadRequest,  // 补全当前数据结构或表达式的这一项。
  DeleteThreadRequest,  // 补全当前数据结构或表达式的这一项。
  OkResponse,  // 补全当前数据结构或表达式的这一项。
  PinThreadRequest,
  RenameThreadRequest,  // 补全当前数据结构或表达式的这一项。
  ThreadMessagesResponse,  // 补全当前数据结构或表达式的这一项。
  ThreadStateResponse,  // 补全当前数据结构或表达式的这一项。
} from '@/protocol/api';  // 使用这段固定文本、标签或类名。
import { useInspectorStore } from '@/features/diagnostics/store';
import { httpGet, httpPost } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { useKnowledgeStore } from './runtime/attachments';
import { useChatStore } from './runtime/store';

// 会话列表、消息和图快照分别缓存，精确失效可减少无关业务请求。
export const threadQueryKeys = {  // 补全当前数据结构或表达式的这一项。
  list: ['threads', 'list'] as const,  // 提供 list 的值或类型约束。
  messages: (threadId: string) => ['threads', 'messages', threadId] as const,  // 记录按时间排列的消息。
  state: (threadId: string) => ['threads', 'state', threadId] as const,  // 记录上一步的运行快照。
};  // 结束或衔接当前声明、表达式或组件参数。

export function useThreadList() {  // 声明 useThreadList 的调用入口及其输入约定。
  return useQuery({  // 以当前分支的结果结束本步骤。
    queryKey: threadQueryKeys.list,  // 记录以稳定键组织服务端缓存。
    queryFn: ({ signal }) => httpGet<ChatThreadItem[]>('/chat-thread/list', undefined, signal),  // 记录执行获取最新数据的请求。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useCreateThread() {  // 声明 useCreateThread 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: CreateThreadRequest = {}) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<CreateThreadRequest, ChatThreadItem>('/chat-thread/create', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useRenameThread() {  // 声明 useRenameThread 的调用入口及其输入约定。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  return useMutation({  // 以当前分支的结果结束本步骤。
    mutationFn: (payload: RenameThreadRequest) =>  // 提供 mutationFn 的值或类型约束。
      httpPost<RenameThreadRequest, ChatThreadItem>('/chat-thread/rename', payload),  // 补全当前数据结构或表达式的这一项。
    onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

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

// 乐观删除：点击立即中止在途流、清理前端会话状态并从列表缓存移除，请求失败时回滚并提示错误。
export function useDeleteThread() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: DeleteThreadRequest) =>
      httpPost<DeleteThreadRequest, OkResponse>('/chat-thread/delete', payload),
    onMutate: async (payload) => {
      useChatStore.getState().abortThread(payload.thread_id);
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
export function useThreadMessages(threadId: string | undefined) {  // 声明 useThreadMessages 的调用入口及其输入约定。
  return useQuery({  // 以当前分支的结果结束本步骤。
    queryKey: threadQueryKeys.messages(threadId ?? ''),  // 记录以稳定键组织服务端缓存。
    queryFn: ({ signal }) => httpGet<ThreadMessagesResponse>('/chat-thread/messages', { thread_id: threadId }, signal),  // 记录执行获取最新数据的请求。
    enabled: Boolean(threadId),  // 记录是否启用这项能力。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 诊断快照只在诊断面板打开时读取，不跟随正文请求。
export function useThreadState(threadId: string | undefined, enabled: boolean) {  // 声明 useThreadState 的调用入口及其输入约定。
  return useQuery({  // 以当前分支的结果结束本步骤。
    queryKey: threadQueryKeys.state(threadId ?? ''),  // 记录以稳定键组织服务端缓存。
    queryFn: ({ signal }) => httpGet<ThreadStateResponse>('/chat-thread/state', { thread_id: threadId }, signal),  // 记录执行获取最新数据的请求。
    enabled: Boolean(threadId && enabled),  // 记录是否启用这项能力。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
