import { beforeEach, describe, expect, it } from 'vitest';
import type { ConversationSummary } from '@/protocol/conversations';
import { useChatStore } from './chatStore';

function makeConversation(overrides: Partial<ConversationSummary> = {}): ConversationSummary {
  return {
    id: 'conv-1',
    title: '初始标题',
    model_id: 'model-1',
    pinned: false,
    pinned_at: null,
    created_at: '2026-12-13T08:00:00Z',
    updated_at: '2026-12-13T08:00:00Z',
    ...overrides,
  };
}

describe('chatStore', () => {
  beforeEach(() => {
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      selectedModelId: '',
      messagesByConversation: {},
      streaming: null,
      highlightedCitation: null,
    });
  });

  it('renames a conversation locally without altering other conversations', () => {
    const first = makeConversation({ id: 'conv-1', title: '旧标题' });
    const second = makeConversation({
      id: 'conv-2',
      title: '另一会话',
      updated_at: '2026-12-13T09:00:00Z',
    });
    useChatStore.getState().setConversations([first, second]);

    useChatStore.getState().renameConversationLocal('conv-1', '新标题');

    const list = useChatStore.getState().conversations;
    expect(list.find((c) => c.id === 'conv-1')?.title).toBe('新标题');
    expect(list.find((c) => c.id === 'conv-2')?.title).toBe('另一会话');
  });

  it('keeps pinned conversations ahead of unpinned ones', () => {
    const olderPinned = makeConversation({
      id: 'conv-old',
      pinned: true,
      pinned_at: '2026-12-13T07:00:00Z',
      updated_at: '2026-12-13T07:00:00Z',
    });
    const newerUnpinned = makeConversation({
      id: 'conv-new',
      pinned: false,
      updated_at: '2026-12-13T10:00:00Z',
    });

    useChatStore.getState().setConversations([newerUnpinned, olderPinned]);
    expect(useChatStore.getState().conversations.map((c) => c.id)).toEqual([
      'conv-old',
      'conv-new',
    ]);
  });
});
