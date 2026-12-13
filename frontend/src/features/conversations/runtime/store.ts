// 按会话持有实时运行状态和可序列化请求活跃标记。事件转换由纯 reducer 管理，
// 不可序列化的 AbortController 实例统一托管于 streamRegistry。

import { create } from 'zustand';
import type { ThreadMessagesResponse } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';
import {
  appendOptimisticUserMessage,
  applySseEvent,
  createInitialThreadRuntime,
  hydrateThreadRuntime,
  type ThreadChatRuntime,
} from './reducer';
import {
  abortAllStreamControllers,
  abortStreamController,
  clearStreamController,
  registerStreamController,
} from './streamRegistry';

interface ChatStoreState {
  byThread: Record<string, ThreadChatRuntime>;
  activeRequestThreads: Record<string, true>;
  hydrateThread: (threadId: string, data: ThreadMessagesResponse) => void;
  pushUserMessage: (threadId: string, content: string) => void;
  dispatchEvent: (threadId: string, event: AgentSseEvent) => void;
  setStreamError: (threadId: string, message: string) => void;
  markCancelled: (threadId: string) => void;
  setController: (threadId: string, controller?: AbortController) => void;
  abortThread: (threadId: string) => void;
  removeThread: (threadId: string) => void;
  resetAll: () => void;
}

export const useChatStore = create<ChatStoreState>((set) => ({
  byThread: {},
  activeRequestThreads: {},

  hydrateThread: (threadId, data) =>
    set((state) => ({
      byThread: {
        ...state.byThread,
        [threadId]: hydrateThreadRuntime(
          state.byThread[threadId] ?? createInitialThreadRuntime(),
          data,
        ),
      },
    })),

  pushUserMessage: (threadId, content) =>
    set((state) => ({
      byThread: {
        ...state.byThread,
        [threadId]: appendOptimisticUserMessage(
          state.byThread[threadId] ?? createInitialThreadRuntime(),
          content,
        ),
      },
    })),

  // 只归约事件所属的会话，其他会话视图不受影响。
  dispatchEvent: (threadId, event) =>
    set((state) => ({
      byThread: {
        ...state.byThread,
        [threadId]: applySseEvent(
          state.byThread[threadId] ?? createInitialThreadRuntime(),
          event,
        ),
      },
    })),

  setStreamError: (threadId, message) =>
    set((state) => {
      const current = state.byThread[threadId] ?? createInitialThreadRuntime();
      return {
        byThread: {
          ...state.byThread,
          [threadId]: {
            ...current,
            status: 'error',
            activeTasks: [],
            activeRunId: null,
            errorMessage: message,
          },
        },
      };
    }),

  markCancelled: (threadId) =>
    set((state) => {
      const current = state.byThread[threadId] ?? createInitialThreadRuntime();
      return {
        byThread: {
          ...state.byThread,
          [threadId]: {
            ...current,
            status: current.pendingInterrupt ? 'interrupted' : 'idle',
            activeTasks: [],
            activeRunId: null,
          },
        },
      };
    }),

  setController: (threadId, controller) => {
    if (controller) {
      registerStreamController(threadId, controller);
    } else {
      clearStreamController(threadId);
    }
    set((state) => {
      if (controller) {
        if (state.activeRequestThreads[threadId]) return state;
        return {
          activeRequestThreads: {
            ...state.activeRequestThreads,
            [threadId]: true,
          },
        };
      }
      if (!state.activeRequestThreads[threadId]) return state;
      const nextActive = { ...state.activeRequestThreads };
      delete nextActive[threadId];
      return { activeRequestThreads: nextActive };
    });
  },

  abortThread: (threadId) => {
    abortStreamController(threadId);
  },

  removeThread: (threadId) => {
    abortStreamController(threadId);
    clearStreamController(threadId);
    set((state) => {
      const nextByThread = { ...state.byThread };
      delete nextByThread[threadId];
      const nextActive = { ...state.activeRequestThreads };
      delete nextActive[threadId];
      return { byThread: nextByThread, activeRequestThreads: nextActive };
    });
  },

  // 退出时先中止全部请求，再清空模型草稿和每个会话的运行视图。
  resetAll: () => {
    abortAllStreamControllers();
    set({ byThread: {}, activeRequestThreads: {} });
  },
}));
