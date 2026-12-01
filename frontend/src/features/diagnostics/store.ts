// 保存每个会话的调试记录与图状态投影。调试缓存与用户对话历史分别管理。

import { create } from 'zustand';  // 创建可订阅的界面状态。
import type { ThreadStateResponse } from '@/protocol/api';  // 复用前后端互通的数据契约。
import type { AgentSseEvent } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { APP_CONFIG } from '@/shared/config/env';  // 引入 @/shared/config/env 提供的能力。
import { appendEventRow, finishTokenBatches, type RecordedSseEvent } from './eventLog';  // 引入 ./eventLog 提供的能力。

interface InspectorState {  // 定义 InspectorState 所使用的字段或可选类型。
  isOpen: boolean;  // 提供 isOpen 的值或类型约束。
  eventsByThread: Record<string, RecordedSseEvent[]>;  // 提供 eventsByThread 的值或类型约束。
  liveStateByThread: Record<string, Pick<ThreadStateResponse, 'next_nodes' | 'values'>>;  // 提供 liveStateByThread 的值或类型约束。
  toggleOpen: () => void;  // 提供 toggleOpen 的值或类型约束。
  appendEvent: (threadId: string, event: AgentSseEvent) => void;  // 提供 appendEvent 的值或类型约束。
  finishStream: (threadId: string, runId: string) => void;  // 提供 finishStream 的值或类型约束。
  clearThreadEvents: (threadId: string) => void;  // 提供 clearThreadEvents 的值或类型约束。
  resetAll: () => void;  // 提供 resetAll 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export const useInspectorStore = create<InspectorState>((set) => ({  // 补全当前数据结构或表达式的这一项。
  isOpen: APP_CONFIG.inspectorDefaultOpen,  // 提供 isOpen 的值或类型约束。
  eventsByThread: {},  // 提供 eventsByThread 的值或类型约束。
  liveStateByThread: {},  // 提供 liveStateByThread 的值或类型约束。

  toggleOpen: () => set((state) => ({ isOpen: !state.isOpen })),  // 提供 toggleOpen 的值或类型约束。

  // 将普通事件和 token 聚合保存，并单独保留执行上传的状态快照。
  appendEvent: (threadId, event) =>  // 提供 appendEvent 的值或类型约束。
    set((state) => {  // 执行 set，更新或消费当前数据。
      const current = state.eventsByThread[threadId] ?? [];  // 计算或保存 current。
      const nextEvents = appendEventRow(current, {  // 计算或保存 nextEvents。
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,  // 提供 id 的值或类型约束。
        timestamp: new Date().toLocaleTimeString(),  // 提供 timestamp 的值或类型约束。
        event,  // 补全当前数据结构或表达式的这一项。
      });  // 结束或衔接当前声明、表达式或组件参数。

      const nextLiveState = { ...state.liveStateByThread };  // 计算或保存 nextLiveState。
      if (event.event === 'state_update') {  // 仅在当前条件满足时执行后续逻辑。
        nextLiveState[threadId] = {  // 补全当前数据结构或表达式的这一项。
          next_nodes: event.data.next_nodes,  // 提供 next_nodes 的值或类型约束。
          values: event.data.values,  // 提供 values 的值或类型约束。
        };  // 结束或衔接当前声明、表达式或组件参数。
      }  // 结束或衔接当前声明、表达式或组件参数。

      return {  // 返回这一分支计算出的对象。
        eventsByThread: {  // 提供 eventsByThread 的值或类型约束。
          ...state.eventsByThread,  // 展开已有属性，供当前对象或组件复用。
          [threadId]: nextEvents,  // 补全当前数据结构或表达式的这一项。
        },  // 结束或衔接当前声明、表达式或组件参数。
        liveStateByThread: nextLiveState,  // 提供 liveStateByThread 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }),  // 结束或衔接当前声明、表达式或组件参数。

  finishStream: (threadId, runId) =>  // 提供 finishStream 的值或类型约束。
    set((state) => ({  // 执行 set，更新或消费当前数据。
      eventsByThread: {  // 提供 eventsByThread 的值或类型约束。
        ...state.eventsByThread,  // 展开已有属性，供当前对象或组件复用。
        [threadId]: finishTokenBatches(state.eventsByThread[threadId] ?? [], runId),  // 补全当前数据结构或表达式的这一项。
      },  // 结束或衔接当前声明、表达式或组件参数。
    })),  // 结束或衔接当前声明、表达式或组件参数。

  clearThreadEvents: (threadId) =>  // 提供 clearThreadEvents 的值或类型约束。
    set((state) => ({  // 执行 set，更新或消费当前数据。
      eventsByThread: {  // 提供 eventsByThread 的值或类型约束。
        ...state.eventsByThread,  // 展开已有属性，供当前对象或组件复用。
        [threadId]: [],  // 补全当前数据结构或表达式的这一项。
      },  // 结束或衔接当前声明、表达式或组件参数。
    })),  // 结束或衔接当前声明、表达式或组件参数。

  resetAll: () =>  // 提供 resetAll 的值或类型约束。
    set({  // 执行 set，更新或消费当前数据。
      eventsByThread: {},  // 提供 eventsByThread 的值或类型约束。
      liveStateByThread: {},  // 提供 liveStateByThread 的值或类型约束。
    }),  // 结束或衔接当前声明、表达式或组件参数。
}));  // 结束或衔接当前声明、表达式或组件参数。
