// 保存每个会话的调试记录与图状态投影。调试缓存与用户对话历史分别管理。

import { create } from 'zustand';
import type { ThreadStateResponse } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';
import { APP_CONFIG } from '@/shared/config/env';
import { appendTurnEvent, finishTokenBatches, type DiagnosticTurn } from './eventLog';

interface InspectorState {
  isOpen: boolean;
  turnsByThread: Record<string, DiagnosticTurn[]>;
  liveStateByThread: Record<string, Pick<ThreadStateResponse, 'next_nodes' | 'values'>>;
  toggleOpen: () => void;
  appendEvent: (threadId: string, event: AgentSseEvent, prompt?: string, resumedInterruptId?: string) => void;
  finishStream: (threadId: string, runId: string) => void;
  clearThreadEvents: (threadId: string) => void;
  resetAll: () => void;
}

export const useInspectorStore = create<InspectorState>((set) => ({
  isOpen: APP_CONFIG.inspectorDefaultOpen,
  turnsByThread: {},
  liveStateByThread: {},

  toggleOpen: () => set((state) => ({ isOpen: !state.isOpen })),

  appendEvent: (threadId, event, prompt, resumedInterruptId) =>
    set((state) => {
      const turns = appendTurnEvent(state.turnsByThread[threadId] ?? [], {
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        timestamp: new Date().toLocaleTimeString(),
        event,
      }, prompt, resumedInterruptId);
      const turnsByThread = { ...state.turnsByThread, [threadId]: turns };
      if (event.event !== 'state_update') return { turnsByThread };

      return {
        turnsByThread,
        liveStateByThread: {
          ...state.liveStateByThread,
          [threadId]: { next_nodes: event.data.next_nodes, values: event.data.values },
        },
      };
    }),

  finishStream: (threadId, runId) =>
    set((state) => {
      const turns = state.turnsByThread[threadId];
      if (!turns?.some((turn) => turn.latestRunId === runId)) return state;

      return {
        turnsByThread: {
          ...state.turnsByThread,
          [threadId]: turns.map((turn) => turn.latestRunId === runId
            ? { ...turn, rows: finishTokenBatches(turn.rows, runId) }
            : turn),
        },
      };
    }),

  clearThreadEvents: (threadId) =>
    set((state) => ({ turnsByThread: { ...state.turnsByThread, [threadId]: [] } })),

  resetAll: () => set({ turnsByThread: {}, liveStateByThread: {} }),
}));
