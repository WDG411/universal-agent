import { create } from 'zustand';
import { persist } from 'zustand/middleware';

interface KnowledgeAttachmentStoreState {
  attachedByThread: Record<string, string[]>;
  toggleThreadAttachment: (threadId: string, kbId: string) => void;
  removeDeletedKbFromThreads: (kbId: string) => void;
  resetAll: () => void;
}

export const useKnowledgeStore = create<KnowledgeAttachmentStoreState>()(
  persist(
    (set) => ({
      attachedByThread: {},

      toggleThreadAttachment: (threadId, kbId) =>
        set((state) => {
          const map = state.attachedByThread ?? {};
          const rawCurrent = map[threadId];
          const current = Array.isArray(rawCurrent) ? rawCurrent : [];
          const next = current.includes(kbId)
            ? current.filter((id) => id !== kbId)
            : [...current, kbId];
          return {
            attachedByThread: {
              ...map,
              [threadId]: next,
            },
          };
        }),

      removeDeletedKbFromThreads: (kbId) =>
        set((state) => {
          const map = state.attachedByThread ?? {};
          const next: Record<string, string[]> = {};
          Object.entries(map).forEach(([tid, ids]) => {
            if (Array.isArray(ids)) {
              next[tid] = ids.filter((id) => id !== kbId);
            }
          });
          return { attachedByThread: next };
        }),

      resetAll: () => set({ attachedByThread: {} }),
    }),
    {
      name: 'learn-agent-knowledge-attachments-v2',
    },
  ),
);
