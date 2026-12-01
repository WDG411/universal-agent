// 纯函数归约会话快照和 SSE。正文、进度、工具与人工等待使用独立数据字段。

import type { MessageItem, ThreadMessagesResponse } from '@/protocol/api';
import type { AgentSseEvent, InterruptPayload } from '@/protocol/events';

export type ChatRunStatus = 'idle' | 'streaming' | 'interrupted' | 'error';

export interface ThreadChatRuntime {
  hydrated: boolean;
  messages: MessageItem[];
  status: ChatRunStatus;
  activeRunId: string | null;
  activeTasks: { id: string; node: string }[];
  pendingInterrupt: InterruptPayload | null;
  errorMessage: string | null;
}

export function createInitialThreadRuntime(): ThreadChatRuntime {
  return {
    hydrated: false,
    messages: [],
    status: 'idle',
    activeRunId: null,
    activeTasks: [],
    pendingInterrupt: null,
    errorMessage: null,
  };
}

// 空视图复用同一个稳定引用，避免 Zustand 选择器持续生成新结果。
export const EMPTY_THREAD_RUNTIME: ThreadChatRuntime = Object.freeze(
  createInitialThreadRuntime(),
);

// 流式运行期间优先保留实时进度，防止较旧的服务端请求覆盖当前状态。
export function hydrateThreadRuntime(
  current: ThreadChatRuntime,
  response: ThreadMessagesResponse,
): ThreadChatRuntime {
  if (current.status === 'streaming') {
    return current;
  }
  return {
    ...current,
    hydrated: true,
    messages: response.messages,
    pendingInterrupt: response.pending_interrupt,
    status: response.pending_interrupt ? 'interrupted' : 'idle',
    errorMessage: null,
  };
}

// 开始执行即显示用户消息，完成后从后端历史校正。
export function appendOptimisticUserMessage(
  state: ThreadChatRuntime,
  content: string,
): ThreadChatRuntime {
  const userMessage: MessageItem = {
    id: `local-user-${Date.now()}`,
    role: 'user',
    content,
    tool_calls: [],
  };
  return {
    ...state,
    messages: [...state.messages, userMessage],
    status: 'streaming',
    errorMessage: null,
  };
}

// 工具或正文分片可以先于完整消息到达，按消息 ID 建立可补写占位。
function ensureAssistantMessage(
  messages: MessageItem[],
  messageId: string,
): { list: MessageItem[]; index: number } {
  const existingIdx = messages.findIndex((m) => m.id === messageId);
  if (existingIdx >= 0) {
    return { list: [...messages], index: existingIdx };
  }
  const created: MessageItem = {
    id: messageId,
    role: 'assistant',
    content: '',
    reasoning: '',
    tool_calls: [],
  };
  return { list: [...messages, created], index: messages.length };
}

// 先依据执行标识隔离旧事件，再更新不同类型对应的状态字段。
export function applySseEvent(
  state: ThreadChatRuntime,
  sseEvent: AgentSseEvent,
): ThreadChatRuntime {
  if (
    sseEvent.event !== 'run_start' &&
    sseEvent.event !== 'thread_title' &&
    state.activeRunId !== null &&
    sseEvent.data.run_id !== state.activeRunId
  ) {
    return state;
  }

  switch (sseEvent.event) {
    // 用新执行 ID 初始化当前流并清掉前次遗留的等待标志。
    case 'run_start':
      return {
        ...state,
        status: 'streaming',
        activeRunId: sseEvent.data.run_id,
        activeTasks: [],
        pendingInterrupt: null,
        errorMessage: null,
      };

    case 'node_start': {
      const { task_id, node } = sseEvent.data;
      const id = task_id ?? node;
      return {
        ...state,
        activeTasks: [...state.activeTasks.filter((task) => task.id !== id), { id, node }],
      };
    }

    case 'node_end': {
      const { task_id, node } = sseEvent.data;
      return {
        ...state,
        activeTasks: state.activeTasks.filter((task) => task.id !== (task_id ?? node)),
      };
    }

    // provisional 分片供检查器，进入对话的增量才合并到正文。
    case 'token': {
      if (sseEvent.data.provisional) return state;
      const { message_id, content, reasoning } = sseEvent.data;
      const { list, index } = ensureAssistantMessage(state.messages, message_id);
      const target = list[index];
      list[index] = {
        ...target,
        content: target.content + content,
        reasoning: (target.reasoning ?? '') + (reasoning ?? ''),
      };
      return {
        ...state,
        messages: list,
      };
    }

    // 正式答案覆盖相同消息 ID 的占位正文。
    case 'answer': {
      const { message_id, content } = sseEvent.data;
      const { list, index } = ensureAssistantMessage(state.messages, message_id);
      list[index] = { ...list[index], content };
      return { ...state, messages: list };
    }

    // 使用进度 ID 去重，并写到可回看的过程字段。
    case 'progress': {
      const { message_id, progress_id, text } = sseEvent.data;
      const { list, index } = ensureAssistantMessage(state.messages, message_id);
      const target = list[index];
      const progress = target.progress ?? [];
      if (progress.some((item) => item.progress_id === progress_id)) return state;
      list[index] = { ...target, progress: [...progress, { progress_id, text }] };
      return { ...state, messages: list };
    }

    // 审核撤回的草稿通过消息 ID 从历史视图移除。
    case 'message_remove': {
      const { message_id } = sseEvent.data;
      return {
        ...state,
        messages: state.messages.filter((m) => m.id !== message_id),
      };
    }

    // 先建立工具调用记录，结果异步到达时再回填。
    case 'tool_call': {
      const { run_id, message_id, tool_call_id, name, args } = sseEvent.data;
      const last = state.messages[state.messages.length - 1];
      const targetId = message_id ?? (last?.role === 'assistant' ? last.id : `run-assistant-${run_id}`);
      const { list, index } = ensureAssistantMessage(state.messages, targetId);
      const target = list[index];
      if (target.tool_calls.some((tc) => tc.tool_call_id === tool_call_id)) {
        return state;
      }
      list[index] = {
        ...target,
        tool_calls: [
          ...target.tool_calls,
          {
            tool_call_id,
            name,
            args,
            output: null,
            is_error: false,
          },
        ],
      };
      return {
        ...state,
        messages: list,
      };
    }

    // 按工具调用 ID 接上输出、错误状态和引用快照。
    case 'tool_result': {
      const { tool_call_id, output, is_error, sources } = sseEvent.data;
      const nextMessages = state.messages.map((msg) => {
        if (!msg.tool_calls.some((tc) => tc.tool_call_id === tool_call_id)) {
          return msg;
        }
        return {
          ...msg,
          tool_calls: msg.tool_calls.map((tc) =>
            tc.tool_call_id === tool_call_id ? { ...tc, output, is_error, sources } : tc,
          ),
        };
      });
      return {
        ...state,
        messages: nextMessages,
      };
    }

    // 保存人工输入上下文，暂停当前会话直到决策。
    case 'interrupt': {
      const { interrupt_id, kind, title, description, payload } = sseEvent.data;
      return {
        ...state,
        status: 'interrupted',
        activeTasks: [],
        pendingInterrupt: {
          interrupt_id,
          kind,
          title,
          description,
          payload,
        },
      };
    }

    case 'thread_title':
    case 'state_update':
      return state;

    case 'error':
      return {
        ...state,
        status: 'error',
        activeTasks: [],
        errorMessage: sseEvent.data.message,
      };

    // 把耗时归入本轮用户消息，归还活跃执行标识，并按终态保留等待或错误。
    case 'done': {
      const { duration_ms } = sseEvent.data;
      const userIndex = state.messages.findLastIndex((message) => message.role === 'user');
      const messages = duration_ms != null && userIndex >= 0
        ? state.messages.map((message, index) => index === userIndex ? { ...message, duration_ms } : message)
        : state.messages;
      const nextStatus: ChatRunStatus =
        sseEvent.data.status === 'interrupted'
          ? 'interrupted'
          : sseEvent.data.status === 'error'
            ? 'error'
            : 'idle';
      return {
        ...state,
        messages,
        status: nextStatus,
        activeTasks: [],
        activeRunId: null,
      };
    }
  }
}
