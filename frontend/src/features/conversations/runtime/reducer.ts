// 纯函数归约会话快照与 SSE 事件，支持实时逐 Token 流式渲染及回复后异步违规卡片原地替换。

import type { MessageItem, ThreadMessagesResponse } from '@/protocol/api';
import type { AgentSseEvent, InterruptPayload } from '@/protocol/events';

export type ChatRunStatus = 'idle' | 'streaming' | 'interrupted' | 'error';

export interface CompletedReply {
  runId: string;
  messageId: string;
}

export interface ThreadChatRuntime {
  completedReply?: CompletedReply;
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

// 空视图复用稳定引用，避免 Zustand 选择器反复返回新对象触发重渲染。
export const EMPTY_THREAD_RUNTIME: ThreadChatRuntime = Object.freeze(
  createInitialThreadRuntime(),
);

// 流式运行期间忽略较旧的服务端快照，防止未包含当前轮的历史覆盖实时进度。
export function hydrateThreadRuntime(
  current: ThreadChatRuntime,
  response: ThreadMessagesResponse,
): ThreadChatRuntime {
  if (current.status === 'streaming') {
    return current;
  }
  const keepError = !response.pending_interrupt && current.status === 'error' && Boolean(current.errorMessage);
  return {
    ...current,
    hydrated: true,
    messages: response.messages,
    pendingInterrupt: response.pending_interrupt,
    status: response.pending_interrupt ? 'interrupted' : keepError ? 'error' : 'idle',
    errorMessage: keepError ? current.errorMessage : null,
  };
}

// 发送时立即插入乐观用户消息，流结束后再由服务端历史对齐真实 ID。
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

// 工具调用或正文分片可能先于完整消息到达，按 messageId 建立可增量补写的助手占位。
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

export function applySseEvent(
  state: ThreadChatRuntime,
  sseEvent: AgentSseEvent,
): ThreadChatRuntime {
  // 按 activeRunId 隔离旧执行的迟到事件；run_start、thread_title 与回复后异步 compliance_violation 不受旧 ID 限制。
  if (
    sseEvent.event !== 'run_start' &&
    sseEvent.event !== 'thread_title' &&
    sseEvent.event !== 'compliance_violation' &&
    state.activeRunId !== null &&
    sseEvent.data.run_id !== state.activeRunId
  ) {
    return state;
  }

  switch (sseEvent.event) {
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

    // 实时流式输出增量：逐 Token 直接写入助手消息气泡。
    case 'token': {
      const { message_id, content, reasoning } = sseEvent.data;
      const { list, index } = ensureAssistantMessage(state.messages, message_id);
      const target = list[index];
      list[index] = {
        ...target,
        content: target.content + content,
        reasoning: (target.reasoning ?? '') + (reasoning ?? ''),
      };
      return { ...state, messages: list };
    }

    case 'answer': {
      const { message_id, content } = sseEvent.data;
      const { list, index } = ensureAssistantMessage(state.messages, message_id);
      list[index] = { ...list[index], content };
      return { ...state, messages: list };
    }

    case 'progress': {
      const { message_id, progress_id, text } = sseEvent.data;
      const { list, index } = ensureAssistantMessage(state.messages, message_id);
      const target = list[index];
      const progress = target.progress ?? [];
      if (progress.some((item) => item.progress_id === progress_id)) return state;
      list[index] = { ...target, progress: [...progress, { progress_id, text }] };
      return { ...state, messages: list };
    }

    // 撤回已流式输出的草稿消息。
    case 'message_remove': {
      const { message_id } = sseEvent.data;
      return {
        ...state,
        messages: state.messages.filter((m) => m.id !== message_id),
      };
    }

    // 回复后异步合规审核触发违规：按原消息位置原地替换为合规告警卡片，不打乱后续新轮次顺序。
    case 'compliance_violation': {
      const { message_id, blocked_message_id, violated_rules, reason, notice } = sseEvent.data;
      const blockedItem: MessageItem = {
        id: blocked_message_id,
        role: 'assistant',
        content: '',
        reasoning: '',
        tool_calls: [],
        compliance_violation: {
          violated_rules,
          reason,
          notice,
        },
      };

      const targetIndex = state.messages.findIndex(
        (m) => (message_id && m.id === message_id) || m.id === blocked_message_id,
      );
      if (targetIndex >= 0) {
        const nextMessages = [...state.messages];
        nextMessages[targetIndex] = blockedItem;
        return {
          ...state,
          messages: nextMessages,
        };
      }

      // 仅当未指定原 message_id 时兜底替换末尾纯正文助手气泡；若指定了 ID 但未命中，则不误覆更新轮次。
      if (!message_id) {
        const nextMessages = [...state.messages];
        if (nextMessages.length > 0) {
          const last = nextMessages[nextMessages.length - 1];
          if (last.role === 'assistant' && !last.tool_calls.length && !last.compliance_violation) {
            nextMessages[nextMessages.length - 1] = blockedItem;
            return { ...state, messages: nextMessages };
          }
        }
        return {
          ...state,
          messages: [...nextMessages, blockedItem],
        };
      }
      return state;
    }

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
      return { ...state, messages: list };
    }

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
      return { ...state, messages: nextMessages };
    }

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

    case 'error':
      return {
        ...state,
        status: 'error',
        activeRunId: null,
        activeTasks: [],
        errorMessage: sseEvent.data.message,
      };

    case 'done': {
      const status = sseEvent.data.status;
      const completedReply =
        status === 'completed' && sseEvent.data.final_message_id
          ? { runId: sseEvent.data.run_id, messageId: sseEvent.data.final_message_id }
          : state.completedReply;
      return {
        ...state,
        completedReply,
        activeRunId: null,
        activeTasks: [],
        status: status === 'interrupted' ? 'interrupted' : status === 'error' ? 'error' : 'idle',
      };
    }

    case 'thread_title':
    case 'state_update':
      return state;
  }
}
