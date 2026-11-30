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

interface ChatStoreState {
  byThread: Record<string, ThreadChatRuntime>;
  controllers: Record<string, AbortController | undefined>;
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
    const controller = get().controllers[threadId];
    controller?.abort();
    get().setController(threadId, undefined);
    get().markCancelled(threadId);
  },

  resetAll: () => {
    Object.values(get().controllers).forEach((ctrl) => ctrl?.abort());
    set({ byThread: {}, controllers: {} });
  },
}));
