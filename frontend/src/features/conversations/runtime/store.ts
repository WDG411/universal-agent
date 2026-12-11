// 按会话持有实时运行状态和请求控制器。事件转换由纯 reducer 管理。

import { create } from 'zustand';  // 创建可订阅的界面状态。
import type { ThreadMessagesResponse } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';  // 复用前后端互通的数据契约。
import {  // 导入下方列出的共享依赖。
  appendOptimisticUserMessage,  // 补全当前数据结构或表达式的这一项。
  applySseEvent,  // 补全当前数据结构或表达式的这一项。
  createInitialThreadRuntime,  // 补全当前数据结构或表达式的这一项。
  hydrateThreadRuntime,  // 补全当前数据结构或表达式的这一项。
  type ThreadChatRuntime,  // 声明 ThreadChatRuntime 的调用入口及其输入约定。
} from './reducer';  // 使用这段固定文本、标签或类名。

interface ChatStoreState {  // 定义 ChatStoreState 所使用的字段或可选类型。
  byThread: Record<string, ThreadChatRuntime>;  // 提供 byThread 的值或类型约束。
  controllers: Record<string, AbortController | undefined>;  // 提供 controllers 的值或类型约束。
  hydrateThread: (threadId: string, data: ThreadMessagesResponse) => void;  // 提供 hydrateThread 的值或类型约束。
  pushUserMessage: (threadId: string, content: string) => void;  // 提供 pushUserMessage 的值或类型约束。
  dispatchEvent: (threadId: string, event: AgentSseEvent) => void;  // 提供 dispatchEvent 的值或类型约束。
  setStreamError: (threadId: string, message: string) => void;  // 提供 setStreamError 的值或类型约束。
  markCancelled: (threadId: string) => void;  // 提供 markCancelled 的值或类型约束。
  setController: (threadId: string, controller?: AbortController) => void;  // 提供 setController 的值或类型约束。
  abortThread: (threadId: string) => void;  // 提供 abortThread 的值或类型约束。
  removeThread: (threadId: string) => void;
  resetAll: () => void;  // 提供 resetAll 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export const useChatStore = create<ChatStoreState>((set, get) => ({  // 补全当前数据结构或表达式的这一项。
  byThread: {},  // 提供 byThread 的值或类型约束。
  controllers: {},  // 提供 controllers 的值或类型约束。

  hydrateThread: (threadId, data) =>  // 提供 hydrateThread 的值或类型约束。
    set((state) => ({  // 执行 set，更新或消费当前数据。
      byThread: {  // 提供 byThread 的值或类型约束。
        ...state.byThread,  // 展开已有属性，供当前对象或组件复用。
        [threadId]: hydrateThreadRuntime(  // 补全当前数据结构或表达式的这一项。
          state.byThread[threadId] ?? createInitialThreadRuntime(),  // 补全当前数据结构或表达式的这一项。
          data,  // 补全当前数据结构或表达式的这一项。
        ),  // 结束或衔接当前声明、表达式或组件参数。
      },  // 结束或衔接当前声明、表达式或组件参数。
    })),  // 结束或衔接当前声明、表达式或组件参数。

  pushUserMessage: (threadId, content) =>  // 提供 pushUserMessage 的值或类型约束。
    set((state) => ({  // 执行 set，更新或消费当前数据。
      byThread: {  // 提供 byThread 的值或类型约束。
        ...state.byThread,  // 展开已有属性，供当前对象或组件复用。
        [threadId]: appendOptimisticUserMessage(  // 补全当前数据结构或表达式的这一项。
          state.byThread[threadId] ?? createInitialThreadRuntime(),  // 补全当前数据结构或表达式的这一项。
          content,  // 补全当前数据结构或表达式的这一项。
        ),  // 结束或衔接当前声明、表达式或组件参数。
      },  // 结束或衔接当前声明、表达式或组件参数。
    })),  // 结束或衔接当前声明、表达式或组件参数。

  // 只归约事件所属的会话，其他会话视图不受影响。
  dispatchEvent: (threadId, event) =>  // 提供 dispatchEvent 的值或类型约束。
    set((state) => ({  // 执行 set，更新或消费当前数据。
      byThread: {  // 提供 byThread 的值或类型约束。
        ...state.byThread,  // 展开已有属性，供当前对象或组件复用。
        [threadId]: applySseEvent(  // 补全当前数据结构或表达式的这一项。
          state.byThread[threadId] ?? createInitialThreadRuntime(),  // 补全当前数据结构或表达式的这一项。
          event,  // 补全当前数据结构或表达式的这一项。
        ),  // 结束或衔接当前声明、表达式或组件参数。
      },  // 结束或衔接当前声明、表达式或组件参数。
    })),  // 结束或衔接当前声明、表达式或组件参数。

  setStreamError: (threadId, message) =>  // 提供 setStreamError 的值或类型约束。
    set((state) => {  // 执行 set，更新或消费当前数据。
      const current = state.byThread[threadId] ?? createInitialThreadRuntime();  // 计算或保存 current。
      return {  // 返回这一分支计算出的对象。
        byThread: {  // 提供 byThread 的值或类型约束。
          ...state.byThread,  // 展开已有属性，供当前对象或组件复用。
          [threadId]: {  // 补全当前数据结构或表达式的这一项。
            ...current,  // 展开已有属性，供当前对象或组件复用。
            status: 'error',  // 记录当前执行或资源状态。
            activeTasks: [],  // 记录当前尚未结束的图任务。
            activeRunId: null,  // 记录用来过滤过期 SSE 的执行 ID。
            errorMessage: message,  // 记录面向用户的错误提示。
          },  // 结束或衔接当前声明、表达式或组件参数。
        },  // 结束或衔接当前声明、表达式或组件参数。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }),  // 结束或衔接当前声明、表达式或组件参数。

  markCancelled: (threadId) =>  // 提供 markCancelled 的值或类型约束。
    set((state) => {  // 执行 set，更新或消费当前数据。
      const current = state.byThread[threadId] ?? createInitialThreadRuntime();  // 计算或保存 current。
      return {  // 返回这一分支计算出的对象。
        byThread: {  // 提供 byThread 的值或类型约束。
          ...state.byThread,  // 展开已有属性，供当前对象或组件复用。
          [threadId]: {  // 补全当前数据结构或表达式的这一项。
            ...current,  // 展开已有属性，供当前对象或组件复用。
            status: current.pendingInterrupt ? 'interrupted' : 'idle',  // 记录当前执行或资源状态。
            activeTasks: [],  // 记录当前尚未结束的图任务。
            activeRunId: null,  // 记录用来过滤过期 SSE 的执行 ID。
          },  // 结束或衔接当前声明、表达式或组件参数。
        },  // 结束或衔接当前声明、表达式或组件参数。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }),  // 结束或衔接当前声明、表达式或组件参数。

  setController: (threadId, controller) =>  // 提供 setController 的值或类型约束。
    set((state) => ({  // 执行 set，更新或消费当前数据。
      controllers: {  // 提供 controllers 的值或类型约束。
        ...state.controllers,  // 展开已有属性，供当前对象或组件复用。
        [threadId]: controller,  // 补全当前数据结构或表达式的这一项。
      },  // 结束或衔接当前声明、表达式或组件参数。
    })),  // 结束或衔接当前声明、表达式或组件参数。

  abortThread: (threadId) => {  // 提供 abortThread 的值或类型约束。
    get().controllers[threadId]?.abort();  // 执行 get，更新或消费当前数据。
  },  // 结束或衔接当前声明、表达式或组件参数。

  removeThread: (threadId) => {
    get().controllers[threadId]?.abort();
    set((state) => {
      const nextByThread = { ...state.byThread };
      delete nextByThread[threadId];
      const nextControllers = { ...state.controllers };
      delete nextControllers[threadId];
      return { byThread: nextByThread, controllers: nextControllers };
    });
  },

  // 退出时先中止全部请求，再清空模型草稿和每个会话的运行视图。
  resetAll: () => {  // 提供 resetAll 的值或类型约束。
    Object.values(get().controllers).forEach((ctrl) => ctrl?.abort());  // 执行 Object.values，更新或消费当前数据。
    set({ byThread: {}, controllers: {} });
  },  // 结束或衔接当前声明、表达式或组件参数。
}));  // 结束或衔接当前声明、表达式或组件参数。
