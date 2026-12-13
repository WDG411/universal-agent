import { lazy, Suspense, useEffect, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { toast } from 'sonner';
import type { ConversationSummary } from '@/protocol/conversations';
import {
  createConversation,
  deleteConversation,
  fetchChatModels,
  fetchConversationMessages,
  fetchConversations,
  streamChatMessage,
  submitHitlDecision,
  updateConversationPin,
} from './chatApi';
import { useChatStore } from './chatStore';
import { ChatComposer } from './components/ChatComposer';
import { ConversationSidebar } from './components/ConversationSidebar';
import { MessageList } from './components/MessageList';

const LazyVoiceCallOverlay = lazy(() => import('@/features/voice/VoiceCallOverlay'));

export function ChatWorkspace() {
  const activeConversationId = useChatStore((state) => state.activeConversationId);
  const selectedModelId = useChatStore((state) => state.selectedModelId);
  const isStreaming = useChatStore((state) => state.streaming !== null);
  const setConversations = useChatStore((state) => state.setConversations);
  const upsertConversation = useChatStore((state) => state.upsertConversation);
  const removeConversation = useChatStore((state) => state.removeConversation);
  const togglePinLocal = useChatStore((state) => state.togglePinLocal);
  const setActiveConversationId = useChatStore((state) => state.setActiveConversationId);
  const setSelectedModelId = useChatStore((state) => state.setSelectedModelId);
  const setMessages = useChatStore((state) => state.setMessages);
  const appendMessage = useChatStore((state) => state.appendMessage);
  const startStreaming = useChatStore((state) => state.startStreaming);
  const appendStreamDelta = useChatStore((state) => state.appendStreamDelta);
  const appendStreamCitation = useChatStore((state) => state.appendStreamCitation);
  const finalizeStreaming = useChatStore((state) => state.finalizeStreaming);
  const applyComplianceReplacement = useChatStore((state) => state.applyComplianceReplacement);
  const attachHitlRequest = useChatStore((state) => state.attachHitlRequest);
  const updateHitlStatus = useChatStore((state) => state.updateHitlStatus);

  const [voiceOpen, setVoiceOpen] = useState(false);
  const streamAbortRef = useRef<AbortController | null>(null);

  const { data: models = [] } = useQuery({
    queryKey: ['chat-models'],
    queryFn: fetchChatModels,
  });

  useEffect(() => {
    if (models.length === 0) {
      if (selectedModelId) {
        setSelectedModelId('');
      }
      return;
    }
    if (!models.some((m) => m.id === selectedModelId)) {
      setSelectedModelId(models[0].id);
    }
  }, [models, selectedModelId, setSelectedModelId]);

  const { data: remoteConversations } = useQuery({
    queryKey: ['conversations'],
    queryFn: fetchConversations,
  });

  useEffect(() => {
    if (remoteConversations) {
      setConversations(remoteConversations);
    }
  }, [remoteConversations, setConversations]);

  const { data: remoteMessages } = useQuery({
    queryKey: ['conversation-messages', activeConversationId],
    queryFn: () => fetchConversationMessages(activeConversationId!),
    enabled: Boolean(activeConversationId),
  });

  useEffect(() => {
    if (activeConversationId && remoteMessages) {
      setMessages(activeConversationId, remoteMessages);
    }
  }, [activeConversationId, remoteMessages, setMessages]);

  async function ensureActiveConversation(titleHint?: string): Promise<string> {
    if (activeConversationId) {
      return activeConversationId;
    }
    try {
      const created = await createConversation({
        title: titleHint?.slice(0, 28) || '新对话',
        model_id: selectedModelId,
      });
      upsertConversation(created);
      setActiveConversationId(created.id);
      return created.id;
    } catch {
      const localId = `local-${Date.now()}`;
      const now = new Date().toISOString();
      const localConv: ConversationSummary = {
        id: localId,
        title: titleHint?.slice(0, 28) || '新对话',
        model_id: selectedModelId,
        pinned: false,
        pinned_at: null,
        created_at: now,
        updated_at: now,
      };
      upsertConversation(localConv);
      setActiveConversationId(localId);
      return localId;
    }
  }

  async function handleCreateConversation() {
    try {
      const created = await createConversation({
        title: '新对话',
        model_id: selectedModelId,
      });
      upsertConversation(created);
      setActiveConversationId(created.id);
    } catch {
      const localId = `local-${Date.now()}`;
      const now = new Date().toISOString();
      upsertConversation({
        id: localId,
        title: '新对话',
        model_id: selectedModelId,
        pinned: false,
        pinned_at: null,
        created_at: now,
        updated_at: now,
      });
      setActiveConversationId(localId);
    }
  }

  async function handleTogglePin(conversationId: string, nextPinned: boolean) {
    togglePinLocal(conversationId);
    try {
      const updated = await updateConversationPin(conversationId, nextPinned);
      upsertConversation(updated);
    } catch {
      toast.error('更新置顶状态失败');
    }
  }

  async function handleDeleteConversation(conversationId: string) {
    removeConversation(conversationId);
    try {
      await deleteConversation(conversationId);
    } catch {
      toast.error('删除会话失败');
    }
  }

  async function handleSend(text: string) {
    if (!selectedModelId) {
      toast.error('请先在「模型与 API 配置」中添加你自己的平台与 API Key');
      return;
    }
    const convId = await ensureActiveConversation(text);
    const userMessageId = `user-${Date.now()}`;
    appendMessage(convId, {
      id: userMessageId,
      conversation_id: convId,
      role: 'user',
      content: text,
      created_at: new Date().toISOString(),
    });

    const tempAssistantId = `assistant-${Date.now()}`;
    startStreaming(convId, tempAssistantId);

    const controller = new AbortController();
    streamAbortRef.current = controller;

    try {
      await streamChatMessage(
        {
          conversation_id: convId,
          content: text,
          model_id: selectedModelId,
        },
        {
          signal: controller.signal,
          onReconnect: (attempt) => {
            toast.info(`连接已中断，正在第 ${attempt} 次续传`);
          },
          onEvent: (event, eventId) => {
            switch (event.type) {
              case 'run_started':
                if (event.message_id) {
                  startStreaming(convId, event.message_id);
                }
                break;
              case 'delta':
                appendStreamDelta(event.text, eventId);
                break;
              case 'citation':
                appendStreamCitation(event.citation);
                break;
              case 'hitl_request':
                attachHitlRequest(convId, event.message_id || tempAssistantId, event.payload);
                break;
              case 'compliance_replaced':
                applyComplianceReplacement(convId, event.compliance);
                break;
              case 'run_completed':
                finalizeStreaming(convId);
                break;
              case 'error':
                toast.error(event.message);
                finalizeStreaming(convId);
                break;
            }
          },
        },
      );
      finalizeStreaming(convId);
    } catch (err) {
      finalizeStreaming(convId);
      if (err instanceof Error && err.name !== 'AbortError') {
        toast.error(err.message || '消息发送失败');
      }
    } finally {
      streamAbortRef.current = null;
    }
  }

  function handleStopStreaming() {
    streamAbortRef.current?.abort();
    streamAbortRef.current = null;
    if (activeConversationId) {
      finalizeStreaming(activeConversationId);
    }
  }

  async function handleDecideHitl(approvalId: string, decision: 'approved' | 'rejected') {
    if (!activeConversationId) {
      return;
    }
    try {
      await submitHitlDecision({ approval_id: approvalId, decision });
      updateHitlStatus(activeConversationId, approvalId, decision);
      toast.success(decision === 'approved' ? '已批准执行' : '已拒绝执行');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : '提交审批失败');
    }
  }

  return (
    <div className="flex h-screen w-full overflow-hidden bg-slate-50">
      <ConversationSidebar
        onCreateConversation={() => void handleCreateConversation()}
        onTogglePin={(id, nextPinned) => void handleTogglePin(id, nextPinned)}
        onDeleteConversation={(id) => void handleDeleteConversation(id)}
      />

      <main className="flex min-w-0 flex-1 flex-col">
        {activeConversationId ? (
          <MessageList
            conversationId={activeConversationId}
            onDecideHitl={handleDecideHitl}
          />
        ) : (
          <div className="flex flex-1 items-center justify-center text-sm text-slate-400">
            选择或新建对话开始提问
          </div>
        )}

        <ChatComposer
          models={models}
          isStreaming={isStreaming}
          onSend={(text) => void handleSend(text)}
          onStop={handleStopStreaming}
          onOpenVoiceCall={() => {
            void ensureActiveConversation('语音通话').then(() => setVoiceOpen(true));
          }}
        />
      </main>

      {voiceOpen && activeConversationId ? (
        <Suspense
          fallback={
            <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/40 text-sm text-white">
              正在加载语音通话模块
            </div>
          }
        >
          <LazyVoiceCallOverlay
            conversationId={activeConversationId}
            modelId={selectedModelId}
            onClose={() => setVoiceOpen(false)}
          />
        </Suspense>
      ) : null}
    </div>
  );
}

export default ChatWorkspace;
