// 统一会话运行时状态写入（useChatStore）与 React Query 缓存失效门面：
// 供文本对话工作区、LiveKit WebRTC 与经典 SSE 语音通道共享，消除重复 store 操作与缓存失效逻辑。

import { useMemo } from 'react';
import { useQueryClient, type QueryClient } from '@tanstack/react-query';
import type { AgentSseEvent } from '@/protocol/events';
import { threadQueryKeys } from '../api';
import { useChatStore } from './store';

export interface ThreadSyncFacade {
  pushUserMessage: (threadId: string, content: string) => void;
  dispatchEvent: (threadId: string, event: AgentSseEvent) => void;
  markCancelled: (threadId?: string) => void;
  setStreamError: (threadId: string, message: string) => void;
  setController: (threadId: string, controller?: AbortController) => void;
  invalidateThreadList: () => void;
  invalidateThreadDetails: (threadId?: string) => void;
  invalidateThreadAll: (threadId?: string) => void;
  applyComplianceViolation: (threadId: string, event: Extract<AgentSseEvent, { event: 'compliance_violation' }>) => void;
}

export function createThreadSyncFacade(queryClient: QueryClient): ThreadSyncFacade {
  const invalidateThreadList = () => {
    void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
  };

  const invalidateThreadDetails = (threadId?: string) => {
    if (!threadId) return;
    void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(threadId) });
    void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(threadId) });
  };

  return {
    pushUserMessage: (threadId, content) => {
      useChatStore.getState().pushUserMessage(threadId, content);
    },
    dispatchEvent: (threadId, event) => {
      useChatStore.getState().dispatchEvent(threadId, event);
    },
    markCancelled: (threadId) => {
      if (!threadId) return;
      useChatStore.getState().markCancelled(threadId);
    },
    setStreamError: (threadId, message) => {
      useChatStore.getState().setStreamError(threadId, message);
    },
    setController: (threadId, controller) => {
      useChatStore.getState().setController(threadId, controller);
    },
    invalidateThreadList,
    invalidateThreadDetails,
    invalidateThreadAll: (threadId) => {
      invalidateThreadList();
      invalidateThreadDetails(threadId);
    },
    applyComplianceViolation: (threadId, event) => {
      useChatStore.getState().dispatchEvent(threadId, event);
      invalidateThreadDetails(threadId);
    },
  };
}

export function useThreadSyncFacade(): ThreadSyncFacade {
  const queryClient = useQueryClient();
  return useMemo(() => createThreadSyncFacade(queryClient), [queryClient]);
}
