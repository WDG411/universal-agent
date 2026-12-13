import type {
  ChatMessage,
  ChatSseEvent,
  ConversationSummary,
  HitlDecisionRequest,
  ModelOption,
  SendMessageRequest,
} from '@/protocol/conversations';
import { apiDelete, apiGet, apiPatch, apiPost } from '@/shared/api/http';
import { readSseStream, type SseFrame } from '@/shared/api/sseStream';

export const DEFAULT_CHAT_MODELS: ModelOption[] = [
  {
    id: 'deepseek-v3-chat',
    label: 'DeepSeek V3',
    provider: 'DeepSeek',
    is_free: true,
    context_window: 65_536,
  },
  {
    id: 'qwen-2.5-72b-instruct',
    label: 'Qwen 2.5 72B',
    provider: 'Qwen',
    is_free: true,
    context_window: 131_072,
  },
  {
    id: 'gemini-2.5-pro',
    label: 'Gemini 2.5 Pro',
    provider: 'Google',
    is_free: false,
    context_window: 1_000_000,
    supports_vision: true,
  },
];

function unwrapList<T>(value: unknown, key: string): T[] {
  if (Array.isArray(value)) {
    return value as T[];
  }
  if (value && typeof value === 'object') {
    const nested = (value as Record<string, unknown>)[key];
    if (Array.isArray(nested)) {
      return nested as T[];
    }
  }
  return [];
}

export async function fetchConversations(): Promise<ConversationSummary[]> {
  const res = await apiGet<unknown>('/api/conversations');
  return unwrapList<ConversationSummary>(res, 'items');
}

export function createConversation(payload: {
  title?: string;
  model_id: string;
}): Promise<ConversationSummary> {
  return apiPost<ConversationSummary>('/api/conversations', payload);
}

export function updateConversationPin(
  conversationId: string,
  pinned: boolean,
): Promise<ConversationSummary> {
  return apiPatch<ConversationSummary>(`/api/conversations/${conversationId}`, { pinned });
}

export function deleteConversation(conversationId: string): Promise<void> {
  return apiDelete<void>(`/api/conversations/${conversationId}`);
}

export async function fetchConversationMessages(conversationId: string): Promise<ChatMessage[]> {
  const res = await apiGet<unknown>(`/api/conversations/${conversationId}/messages`);
  return unwrapList<ChatMessage>(res, 'messages');
}

export async function fetchChatModels(): Promise<ModelOption[]> {
  try {
    const res = await apiGet<unknown>('/api/models');
    const models = unwrapList<ModelOption>(res, 'models');
    return models.length > 0 ? models : DEFAULT_CHAT_MODELS;
  } catch {
    return DEFAULT_CHAT_MODELS;
  }
}

export function submitHitlDecision(payload: HitlDecisionRequest): Promise<void> {
  return apiPost<void>(`/api/approvals/${payload.approval_id}/decision`, {
    decision: payload.decision,
    comment: payload.comment,
  });
}

function parseChatSseFrame(frame: SseFrame): ChatSseEvent | null {
  try {
    const parsed = JSON.parse(frame.data) as Record<string, unknown>;
    const eventType =
      typeof parsed.type === 'string' ? parsed.type : frame.event;

    switch (eventType) {
      case 'run_started':
        return {
          type: 'run_started',
          run_id: String(parsed.run_id ?? ''),
          message_id: String(parsed.message_id ?? ''),
        };
      case 'delta':
        return {
          type: 'delta',
          message_id: String(parsed.message_id ?? ''),
          text: String(parsed.text ?? ''),
        };
      case 'citation':
        if (parsed.citation && typeof parsed.citation === 'object') {
          return {
            type: 'citation',
            message_id: String(parsed.message_id ?? ''),
            citation: parsed.citation as ChatSseEvent & { type: 'citation' } extends {
              citation: infer C;
            }
              ? C
              : never,
          };
        }
        return null;
      case 'hitl_request':
        if (parsed.payload && typeof parsed.payload === 'object') {
          return {
            type: 'hitl_request',
            message_id: String(parsed.message_id ?? ''),
            payload: parsed.payload as ChatSseEvent & { type: 'hitl_request' } extends {
              payload: infer P;
            }
              ? P
              : never,
          };
        }
        return null;
      case 'compliance_replaced':
        if (parsed.compliance && typeof parsed.compliance === 'object') {
          return {
            type: 'compliance_replaced',
            message_id: String(parsed.message_id ?? ''),
            compliance: parsed.compliance as ChatSseEvent & { type: 'compliance_replaced' } extends {
              compliance: infer R;
            }
              ? R
              : never,
          };
        }
        return null;
      case 'run_completed':
        return {
          type: 'run_completed',
          run_id: String(parsed.run_id ?? ''),
          message_id: String(parsed.message_id ?? ''),
          finish_reason:
            typeof parsed.finish_reason === 'string' ? parsed.finish_reason : undefined,
        };
      case 'error':
        return {
          type: 'error',
          code: String(parsed.code ?? 'STREAM_ERROR'),
          message: String(parsed.message ?? '流式响应中断'),
        };
      default:
        return null;
    }
  } catch {
    return null;
  }
}

export async function streamChatMessage(
  request: SendMessageRequest,
  handlers: {
    signal?: AbortSignal;
    onEvent: (event: ChatSseEvent, eventId: string | null) => void;
    onReconnect?: (attempt: number, lastEventId: string | null) => void;
  },
): Promise<{ lastEventId: string | null }> {
  return readSseStream(`/api/conversations/${request.conversation_id}/messages:stream`, {
    method: 'POST',
    body: {
      content: request.content,
      model_id: request.model_id,
      kb_ids: request.kb_ids,
    },
    signal: handlers.signal,
    onReconnect: (attempt, lastEventId) => {
      handlers.onReconnect?.(attempt, lastEventId);
    },
    onEvent: (frame) => {
      const parsed = parseChatSseFrame(frame);
      if (parsed) {
        handlers.onEvent(parsed, frame.id);
      }
    },
  });
}
