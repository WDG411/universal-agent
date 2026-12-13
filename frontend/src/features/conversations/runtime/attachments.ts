// 按会话持久化挂载关系。原存储键继续支撑旧页面保存的挂载记录。

import { create } from 'zustand';  // 创建可订阅的界面状态。
import { persist } from 'zustand/middleware';  // 引入 zustand/middleware 提供的能力。

export const DRAFT_THREAD_KEY = '__draft__';

interface KnowledgeAttachmentStoreState {  // 定义 KnowledgeAttachmentStoreState 所使用的字段或可选类型。
  attachedByThread: Record<string, string[]>;  // 提供 attachedByThread 的值或类型约束。
  toggleThreadAttachment: (threadId: string, kbId: string) => void;  // 提供 toggleThreadAttachment 的值或类型约束。
  migrateThreadAttachments: (fromThreadId: string, toThreadId: string) => void;
  removeDeletedKbFromThreads: (kbId: string) => void;  // 提供 removeDeletedKbFromThreads 的值或类型约束。
  removeThread: (threadId: string) => void;
  resetAll: () => void;  // 提供 resetAll 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export const useKnowledgeStore = create<KnowledgeAttachmentStoreState>()(  // 补全当前数据结构或表达式的这一项。
  persist(  // 执行 persist，更新或消费当前数据。
    (set) => ({  // 补全当前数据结构或表达式的这一项。
      attachedByThread: {},  // 提供 attachedByThread 的值或类型约束。

      toggleThreadAttachment: (threadId, kbId) =>  // 提供 toggleThreadAttachment 的值或类型约束。
        set((state) => {  // 执行 set，更新或消费当前数据。
          const map = state.attachedByThread ?? {};  // 计算或保存 map。
          const rawCurrent = map[threadId];  // 计算或保存 rawCurrent。
          const current = Array.isArray(rawCurrent) ? rawCurrent : [];  // 计算或保存 current。
          const next = current.includes(kbId)  // 计算或保存 next。
            ? current.filter((id) => id !== kbId)  // 补全当前数据结构或表达式的这一项。
            : [...current, kbId];  // 补全当前数据结构或表达式的这一项。
          return {  // 返回这一分支计算出的对象。
            attachedByThread: {  // 提供 attachedByThread 的值或类型约束。
              ...map,  // 展开已有属性，供当前对象或组件复用。
              [threadId]: next,  // 补全当前数据结构或表达式的这一项。
            },  // 结束或衔接当前声明、表达式或组件参数。
          };  // 结束或衔接当前声明、表达式或组件参数。
        }),  // 结束或衔接当前声明、表达式或组件参数。

      // 首次发送消息正式创建会话时，把草稿态已选知识库无缝迁移到真实会话并清空草稿记录。
      migrateThreadAttachments: (fromThreadId, toThreadId) =>
        set((state) => {
          const map = state.attachedByThread ?? {};
          const rawDraft = map[fromThreadId];
          const draftIds = Array.isArray(rawDraft) ? rawDraft : [];
          if (draftIds.length === 0) return state;
          const next = { ...map };
          delete next[fromThreadId];
          next[toThreadId] = draftIds;
          return { attachedByThread: next };
        }),

      // 删除知识库后清理所有会话上对该库的关联。
      removeDeletedKbFromThreads: (kbId) =>  // 提供 removeDeletedKbFromThreads 的值或类型约束。
        set((state) => {  // 执行 set，更新或消费当前数据。
          const map = state.attachedByThread ?? {};  // 计算或保存 map。
          const next: Record<string, string[]> = {};  // 计算或保存 next。
          Object.entries(map).forEach(([tid, ids]) => {  // 执行 Object.entries，更新或消费当前数据。
            if (Array.isArray(ids)) {  // 仅在当前条件满足时执行后续逻辑。
              next[tid] = ids.filter((id) => id !== kbId);  // 补全当前数据结构或表达式的这一项。
            }  // 结束或衔接当前声明、表达式或组件参数。
          });  // 结束或衔接当前声明、表达式或组件参数。
          return { attachedByThread: next };  // 返回这一分支计算出的对象。
        }),  // 结束或衔接当前声明、表达式或组件参数。

      removeThread: (threadId) =>
        set((state) => {
          const map = state.attachedByThread ?? {};
          if (!(threadId in map)) return state;
          const next = { ...map };
          delete next[threadId];
          return { attachedByThread: next };
        }),

      resetAll: () => set({ attachedByThread: {} }),  // 提供 resetAll 的值或类型约束。
    }),  // 结束或衔接当前声明、表达式或组件参数。
    {  // 结束或衔接当前声明、表达式或组件参数。
      name: 'learn-agent-knowledge-attachments-v2',  // 提供 name 的值或类型约束。
    },  // 结束或衔接当前声明、表达式或组件参数。
  ),  // 结束或衔接当前声明、表达式或组件参数。
);  // 结束或衔接当前声明、表达式或组件参数。

export function forgetKnowledgeAttachment(kbId: string) {  // 声明 forgetKnowledgeAttachment 的调用入口及其输入约定。
  useKnowledgeStore.getState().removeDeletedKbFromThreads(kbId);  // 执行 useKnowledgeStore.getState，更新或消费当前数据。
}  // 结束或衔接当前声明、表达式或组件参数。
