import { create } from 'zustand';
import type {
  ChatMessage,
  CitationRef,
  ComplianceReplacement,
  ConversationSummary,
  HitlApprovalPayload,
  HitlDecisionStatus,
} from '@/protocol/conversations';

export function sortConversationsPinnedFirst(
  items: ConversationSummary[],
): ConversationSummary[] {
  return [...items].sort((a, b) => {
    if (a.pinned !== b.pinned) {
      return a.pinned ? -1 : 1;
    }
    if (a.pinned && b.pinned) {
      const aPin = a.pinned_at ?? a.updated_at;
      const bPin = b.pinned_at ?? b.updated_at;
      if (aPin !== bPin) {
        return bPin.localeCompare(aPin);
      }
    }
    return b.updated_at.localeCompare(a.updated_at);
  });
}

export interface StreamingDraft {
  conversationId: string;
  messageId: string;
  content: string;
  citations: CitationRef[];
  lastEventId: string | null;
}

export interface ChatState {
  conversations: ConversationSummary[];
  activeConversationId: string | null;
  selectedModelId: string;
  messagesByConversation: Record<string, ChatMessage[]>;
  streaming: StreamingDraft | null;
  highlightedCitation: CitationRef | null;
  setConversations: (items: ConversationSummary[]) => void;
  upsertConversation: (item: ConversationSummary) => void;
  renameConversationLocal: (conversationId: string, title: string) => void;
  removeConversation: (conversationId: string) => void;
  togglePinLocal: (conversationId: string) => void;
  setActiveConversationId: (conversationId: string | null) => void;
  setSelectedModelId: (modelId: string) => void;
  setMessages: (conversationId: string, messages: ChatMessage[]) => void;
  appendMessage: (conversationId: string, message: ChatMessage) => void;
  startStreaming: (conversationId: string, messageId: string) => void;
  appendStreamDelta: (text: string, lastEventId: string | null) => void;
  appendStreamCitation: (citation: CitationRef) => void;
  finalizeStreaming: (conversationId: string) => void;
  applyComplianceReplacement: (conversationId: string, compliance: ComplianceReplacement) => void;
  attachHitlRequest: (
    conversationId: string,
    messageId: string,
    payload: HitlApprovalPayload,
  ) => void;
  updateHitlStatus: (
    conversationId: string,
    approvalId: string,
    status: HitlDecisionStatus,
  ) => void;
  setHighlightedCitation: (citation: CitationRef | null) => void;
}

export const DEFAULT_MODEL_ID = '';

export const useChatStore = create<ChatState>((set) => ({
  conversations: [],
  activeConversationId: null,
  selectedModelId: DEFAULT_MODEL_ID,
  messagesByConversation: {},
  streaming: null,
  highlightedCitation: null,

  setConversations: (items) =>
    set((state) => {
      const sorted = sortConversationsPinnedFirst(items);
      const activeExists = sorted.some((c) => c.id === state.activeConversationId);
      return {
        conversations: sorted,
        activeConversationId: activeExists
          ? state.activeConversationId
          : (sorted[0]?.id ?? null),
      };
    }),

  upsertConversation: (item) =>
    set((state) => {
      const filtered = state.conversations.filter((c) => c.id !== item.id);
      return {
        conversations: sortConversationsPinnedFirst([item, ...filtered]),
      };
    }),

  renameConversationLocal: (conversationId, title) =>
    set((state) => ({
      conversations: state.conversations.map((item) =>
        item.id === conversationId ? { ...item, title } : item,
      ),
    })),

  removeConversation: (conversationId) =>
    set((state) => {
      const remaining = state.conversations.filter((c) => c.id !== conversationId);
      const nextMessages = { ...state.messagesByConversation };
      delete nextMessages[conversationId];
      return {
        conversations: remaining,
        messagesByConversation: nextMessages,
        activeConversationId:
          state.activeConversationId === conversationId
            ? (remaining[0]?.id ?? null)
            : state.activeConversationId,
      };
    }),

  togglePinLocal: (conversationId) =>
    set((state) => {
      const now = new Date().toISOString();
      const updated = state.conversations.map((item) =>
        item.id === conversationId
          ? {
              ...item,
              pinned: !item.pinned,
              pinned_at: !item.pinned ? now : null,
            }
          : item,
      );
      return {
        conversations: sortConversationsPinnedFirst(updated),
      };
    }),

  setActiveConversationId: (conversationId) =>
    set({
      activeConversationId: conversationId,
      highlightedCitation: null,
    }),

  setSelectedModelId: (modelId) => set({ selectedModelId: modelId }),

  setMessages: (conversationId, messages) =>
    set((state) => ({
      messagesByConversation: {
        ...state.messagesByConversation,
        [conversationId]: messages,
      },
    })),

  appendMessage: (conversationId, message) =>
    set((state) => {
      const existing = state.messagesByConversation[conversationId] ?? [];
      return {
        messagesByConversation: {
          ...state.messagesByConversation,
          [conversationId]: [...existing, message],
        },
      };
    }),

  startStreaming: (conversationId, messageId) =>
    set({
      streaming: {
        conversationId,
        messageId,
        content: '',
        citations: [],
        lastEventId: null,
      },
    }),

  appendStreamDelta: (text, lastEventId) =>
    set((state) => {
      if (!state.streaming) {
        return state;
      }
      return {
        streaming: {
          ...state.streaming,
          content: state.streaming.content + text,
          lastEventId: lastEventId ?? state.streaming.lastEventId,
        },
      };
    }),

  appendStreamCitation: (citation) =>
    set((state) => {
      if (!state.streaming) {
        return state;
      }
      const exists = state.streaming.citations.some((item) => item.id === citation.id);
      if (exists) {
        return state;
      }
      return {
        streaming: {
          ...state.streaming,
          citations: [...state.streaming.citations, citation],
        },
      };
    }),

  finalizeStreaming: (conversationId) =>
    set((state) => {
      const draft = state.streaming;
      if (!draft || draft.conversationId !== conversationId) {
        return { streaming: null };
      }
      const existing = state.messagesByConversation[conversationId] ?? [];
      const finalized: ChatMessage = {
        id: draft.messageId,
        conversation_id: conversationId,
        role: 'assistant',
        content: draft.content,
        created_at: new Date().toISOString(),
        citations: draft.citations.length > 0 ? draft.citations : undefined,
        is_streaming: false,
      };
      return {
        streaming: null,
        messagesByConversation: {
          ...state.messagesByConversation,
          [conversationId]: [...existing, finalized],
        },
      };
    }),

  applyComplianceReplacement: (conversationId, compliance) =>
    set((state) => {
      const existing = state.messagesByConversation[conversationId] ?? [];
      const nextList = existing.map((msg) =>
        msg.id === compliance.message_id
          ? {
              ...msg,
              content: compliance.replacement_text,
              compliance,
            }
          : msg,
      );
      return {
        messagesByConversation: {
          ...state.messagesByConversation,
          [conversationId]: nextList,
        },
      };
    }),

  attachHitlRequest: (conversationId, messageId, payload) =>
    set((state) => {
      const existing = state.messagesByConversation[conversationId] ?? [];
      const found = existing.some((msg) => msg.id === messageId);
      const nextList = found
        ? existing.map((msg) => (msg.id === messageId ? { ...msg, hitl: payload } : msg))
        : [
            ...existing,
            {
              id: messageId,
              conversation_id: conversationId,
              role: 'assistant' as const,
              content: payload.summary,
              created_at: new Date().toISOString(),
              hitl: payload,
            },
          ];
      return {
        messagesByConversation: {
          ...state.messagesByConversation,
          [conversationId]: nextList,
        },
      };
    }),

  updateHitlStatus: (conversationId, approvalId, status) =>
    set((state) => {
      const existing = state.messagesByConversation[conversationId] ?? [];
      return {
        messagesByConversation: {
          ...state.messagesByConversation,
          [conversationId]: existing.map((msg) =>
            msg.hitl?.approval_id === approvalId
              ? { ...msg, hitl: { ...msg.hitl, status } }
              : msg,
          ),
        },
      };
    }),

  setHighlightedCitation: (citation) => set({ highlightedCitation: citation }),
}));
