// 按会话持久化挂载关系。原存储键继续支撑旧页面保存的挂载记录。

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

      // 删除知识库后清理所有会话上对该库的关联。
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

export function forgetKnowledgeAttachment(kbId: string) {
  useKnowledgeStore.getState().removeDeletedKbFromThreads(kbId);
}
