// 保存右侧多标签页工作面板状态（固定 SSE 调试标签、动态来源标签页、桌面端可调宽度）及会话调试投影。

import { create } from 'zustand';
import type { ThreadStateResponse } from '@/protocol/api';
import type { AgentSseEvent, KnowledgeSource } from '@/protocol/events';
import { APP_CONFIG } from '@/shared/config/env';
import { appendTurnEvent, finishTokenBatches, type DiagnosticTurn } from './eventLog';

export const SSE_TAB_ID = 'sse-debugger';
const PANEL_WIDTH_STORAGE_KEY = 'agent_side_panel_width';
export const DEFAULT_PANEL_WIDTH = 420;
export const MIN_PANEL_WIDTH = 300;
export const MAX_PANEL_WIDTH = 760;

export interface SourceTabPayload {
  source: KnowledgeSource;
  number?: number;
  kbName?: string;
  cited?: boolean;
}

export interface SidePanelSourceTab {
  id: string;
  kind: 'source';
  title: string;
  payload: SourceTabPayload;
}

function readInitialPanelWidth(): number {
  if (typeof window === 'undefined') return DEFAULT_PANEL_WIDTH;
  try {
    const raw = window.localStorage.getItem(PANEL_WIDTH_STORAGE_KEY);
    const parsed = raw ? Number(raw) : NaN;
    if (Number.isFinite(parsed)) {
      return Math.min(MAX_PANEL_WIDTH, Math.max(MIN_PANEL_WIDTH, Math.round(parsed)));
    }
  } catch {
    // 忽略隐私模式或存储受限异常
  }
  return DEFAULT_PANEL_WIDTH;
}

function persistPanelWidth(width: number) {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(PANEL_WIDTH_STORAGE_KEY, String(Math.round(width)));
  } catch {
    // 忽略存储受限异常
  }
}

interface InspectorState {
  isOpen: boolean;
  panelWidth: number;
  activeTabId: string;
  tabs: SidePanelSourceTab[];
  turnsByThread: Record<string, DiagnosticTurn[]>;
  liveStateByThread: Record<string, Pick<ThreadStateResponse, 'next_nodes' | 'values'>>;
  toggleOpen: () => void;
  setOpen: (open: boolean) => void;
  setPanelWidth: (width: number) => void;
  setActiveTab: (tabId: string) => void;
  openSourceTab: (payload: SourceTabPayload) => void;
  closeTab: (tabId: string) => void;
  appendEvent: (threadId: string, event: AgentSseEvent, prompt?: string, resumedInterruptId?: string) => void;
  finishStream: (threadId: string, runId: string) => void;
  clearThreadEvents: (threadId: string) => void;
  removeThread: (threadId: string) => void;
  resetAll: () => void;
}

export const useInspectorStore = create<InspectorState>((set) => ({
  isOpen: APP_CONFIG.inspectorDefaultOpen,
  panelWidth: readInitialPanelWidth(),
  activeTabId: SSE_TAB_ID,
  tabs: [],
  turnsByThread: {},
  liveStateByThread: {},

  toggleOpen: () => set((state) => ({ isOpen: !state.isOpen })),
  setOpen: (open) => set({ isOpen: open }),

  setPanelWidth: (width) => {
    const clamped = Math.min(MAX_PANEL_WIDTH, Math.max(MIN_PANEL_WIDTH, Math.round(width)));
    persistPanelWidth(clamped);
    set({ panelWidth: clamped });
  },

  setActiveTab: (tabId) => set((state) => {
    if (tabId === SSE_TAB_ID || state.tabs.some((tab) => tab.id === tabId)) {
      return { activeTabId: tabId };
    }
    return state;
  }),

  openSourceTab: (payload) =>
    set((state) => {
      const tabId = `source:${payload.source.parent_id}`;
      const existingIndex = state.tabs.findIndex((tab) => tab.id === tabId);
      const nextTab: SidePanelSourceTab = {
        id: tabId,
        kind: 'source',
        title: payload.source.file_name,
        payload,
      };
      const tabs = existingIndex >= 0
        ? state.tabs.map((tab, index) => (index === existingIndex ? nextTab : tab))
        : [...state.tabs, nextTab];
      return {
        isOpen: true,
        activeTabId: tabId,
        tabs,
      };
    }),

  closeTab: (tabId) =>
    set((state) => {
      if (tabId === SSE_TAB_ID) return state;
      const idx = state.tabs.findIndex((tab) => tab.id === tabId);
      if (idx < 0) return state;
      const nextTabs = state.tabs.filter((tab) => tab.id !== tabId);
      let nextActive = state.activeTabId;
      if (state.activeTabId === tabId) {
        nextActive = nextTabs[idx]?.id ?? nextTabs[idx - 1]?.id ?? SSE_TAB_ID;
      }
      return { tabs: nextTabs, activeTabId: nextActive };
    }),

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

  removeThread: (threadId) =>
    set((state) => {
      if (!(threadId in state.turnsByThread) && !(threadId in state.liveStateByThread)) {
        return state;
      }
      const turnsByThread = { ...state.turnsByThread };
      delete turnsByThread[threadId];
      const liveStateByThread = { ...state.liveStateByThread };
      delete liveStateByThread[threadId];
      return { turnsByThread, liveStateByThread };
    }),

  resetAll: () => set({ activeTabId: SSE_TAB_ID, tabs: [], turnsByThread: {}, liveStateByThread: {} }),
}));
