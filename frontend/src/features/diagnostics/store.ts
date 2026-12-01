// 保存每个会话的调试记录与图状态投影。调试缓存与用户对话历史分别管理。

import { create } from 'zustand';
import type { ThreadStateResponse } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';
import { APP_CONFIG } from '@/shared/config/env';
import { appendEventRow, finishTokenBatches, type RecordedSseEvent } from './eventLog';

interface InspectorState {
  isOpen: boolean;
  eventsByThread: Record<string, RecordedSseEvent[]>;
  liveStateByThread: Record<string, Pick<ThreadStateResponse, 'next_nodes' | 'values'>>;
  toggleOpen: () => void;
  appendEvent: (threadId: string, event: AgentSseEvent) => void;
  finishStream: (threadId: string, runId: string) => void;
  clearThreadEvents: (threadId: string) => void;
  resetAll: () => void;
}

export const useInspectorStore = create<InspectorState>((set) => ({
  isOpen: APP_CONFIG.inspectorDefaultOpen,
  eventsByThread: {},
  liveStateByThread: {},

  toggleOpen: () => set((state) => ({ isOpen: !state.isOpen })),

  // 将普通事件和 token 聚合保存，并单独保留执行上传的状态快照。
  appendEvent: (threadId, event) =>
    set((state) => {
      const current = state.eventsByThread[threadId] ?? [];
      const nextEvents = appendEventRow(current, {
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        timestamp: new Date().toLocaleTimeString(),
        event,
      });

      const nextLiveState = { ...state.liveStateByThread };
      if (event.event === 'state_update') {
        nextLiveState[threadId] = {
          next_nodes: event.data.next_nodes,
          values: event.data.values,
        };
      }

      return {
        eventsByThread: {
          ...state.eventsByThread,
          [threadId]: nextEvents,
        },
        liveStateByThread: nextLiveState,
      };
    }),

  finishStream: (threadId, runId) =>
    set((state) => ({
      eventsByThread: {
        ...state.eventsByThread,
        [threadId]: finishTokenBatches(state.eventsByThread[threadId] ?? [], runId),
      },
    })),

  clearThreadEvents: (threadId) =>
    set((state) => ({
      eventsByThread: {
        ...state.eventsByThread,
        [threadId]: [],
      },
    })),

  resetAll: () =>
    set({
      eventsByThread: {},
      liveStateByThread: {},
    }),
}));
