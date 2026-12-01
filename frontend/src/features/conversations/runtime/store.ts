// 按会话持有实时运行状态和请求控制器。事件转换由纯 reducer 管理。

import { create } from 'zustand';
import type { ModelRole, ModelSelections, ThreadMessagesResponse } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';
import {
  appendOptimisticUserMessage,
  applySseEvent,
  createInitialThreadRuntime,
  hydrateThreadRuntime,
  type ThreadChatRuntime,
} from './reducer';

interface ChatStoreState {
  byThread: Record<string, ThreadChatRuntime>;
  controllers: Record<string, AbortController | undefined>;
  modelSelections: ModelSelections;
  selectModel: (role: ModelRole, model?: string) => void;
  hydrateThread: (threadId: string, data: ThreadMessagesResponse) => void;
  pushUserMessage: (threadId: string, content: string) => void;
  dispatchEvent: (threadId: string, event: AgentSseEvent) => void;
  setStreamError: (threadId: string, message: string) => void;
  markCancelled: (threadId: string) => void;
  setController: (threadId: string, controller?: AbortController) => void;
  abortThread: (threadId: string) => void;
  resetAll: () => void;
}

export const useChatStore = create<ChatStoreState>((set, get) => ({
  byThread: {},
  controllers: {},
  modelSelections: {},

  // 保存下一轮模型覆盖。选回默认时移除已有选择。
  selectModel: (role, model) => set((state) => {
    const selections = { ...state.modelSelections };
    if (model) selections[role] = model;
    else delete selections[role];
    return { modelSelections: selections };
  }),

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

  setController: (threadId, controller) =>
    set((state) => ({
      controllers: {
        ...state.controllers,
        [threadId]: controller,
      },
    })),

  abortThread: (threadId) => {
    get().controllers[threadId]?.abort();
  },

  // 退出时先中止全部请求，再清空模型草稿和每个会话的运行视图。
  resetAll: () => {
    Object.values(get().controllers).forEach((ctrl) => ctrl?.abort());
    set({ byThread: {}, controllers: {}, modelSelections: {} });
  },
}));
