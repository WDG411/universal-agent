import { useCallback, useEffect, useMemo, useState } from 'react';
import { useLocation, useNavigate, useParams } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import { useAuthStore } from '@/features/auth/store';
import { useAgentList } from '@/features/chat/api';
import { ChatView } from '@/features/chat/components/ChatView';
import { useChatStream } from '@/features/chat/hooks/useChatStream';
import { useChatStore } from '@/features/chat/store';
import { InspectorDrawer } from '@/features/inspector/components/InspectorDrawer';
import { useInspectorStore } from '@/features/inspector/store';
import { useKnowledgeBaseList, useKnowledgeIngestionEvents } from '@/features/knowledge/api';
import { KnowledgeWorkspace } from '@/features/knowledge/components/KnowledgeWorkspace';
import { useKnowledgeStore } from '@/features/knowledge/store';
import {
  threadQueryKeys,
  useCreateThread,
  useDeleteThread,
  useRenameThread,
  useThreadList,
  useThreadMessages,
  useThreadState,
} from '@/features/threads/api';
import { ThreadSidebar, type WorkspaceSection } from '@/features/threads/components/ThreadSidebar';
import type { AgentSseEvent } from '@/protocol/events';

const EMPTY_IDS: string[] = [];

export function AppLayout() {
  const { threadId } = useParams<{ threadId?: string }>();
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [userSelectedAgentId, setUserSelectedAgentId] = useState<string>('');

  const activeSection: WorkspaceSection = location.pathname.startsWith('/knowledge')
    ? 'knowledge'
    : 'chat';

  const user = useAuthStore((s) => s.user);
  const logout = useAuthStore((s) => s.logout);

  const isInspectorOpen = useInspectorStore((s) => s.isOpen);
  const toggleInspector = useInspectorStore((s) => s.toggleOpen);
  const appendInspectorEvent = useInspectorStore((s) => s.appendEvent);
  const resetInspector = useInspectorStore((s) => s.resetAll);

  const kbListQuery = useKnowledgeBaseList();
  useKnowledgeIngestionEvents();
  const knowledgeBases = useMemo(
    () => (Array.isArray(kbListQuery.data) ? kbListQuery.data : []),
    [kbListQuery.data],
  );
  const rawAttachedKbIds = useKnowledgeStore((s) => {
    const ids = threadId ? s.attachedByThread?.[threadId] : undefined;
    return Array.isArray(ids) ? ids : EMPTY_IDS;
  });
  const attachedKbIds = useMemo(
    () => rawAttachedKbIds.filter((id) => knowledgeBases.some((kb) => kb.kb_id === id)),
    [knowledgeBases, rawAttachedKbIds],
  );
  const toggleThreadAttachment = useKnowledgeStore((s) => s.toggleThreadAttachment);
  const resetKnowledge = useKnowledgeStore((s) => s.resetAll);

  const hydrateThread = useChatStore((s) => s.hydrateThread);
  const resetChat = useChatStore((s) => s.resetAll);

  const agentListQuery = useAgentList();
  const agents = Array.isArray(agentListQuery.data) ? agentListQuery.data : [];
  const defaultOrchestratorId =
    agents.find((a) => a.tier === 'orchestrator')?.agent_id ?? agents[0]?.agent_id ?? '';
  const effectiveAgentId =
    userSelectedAgentId && agents.some((a) => a.agent_id === userSelectedAgentId)
      ? userSelectedAgentId
      : defaultOrchestratorId;

  const threadListQuery = useThreadList();
  const createThreadMutation = useCreateThread();
  const renameThreadMutation = useRenameThread();
  const deleteThreadMutation = useDeleteThread();
  const messagesQuery = useThreadMessages(threadId, effectiveAgentId);
  const stateQuery = useThreadState(threadId, effectiveAgentId);

  useEffect(() => {
    if (threadId && messagesQuery.data) {
      hydrateThread(threadId, messagesQuery.data);
    }
  }, [hydrateThread, messagesQuery.data, threadId]);

  const handleSseEvent = useCallback(
    (tid: string, event: AgentSseEvent) => {
      if (event.event === 'thread_title' && event.data.thread_id === tid) {
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
      }
      appendInspectorEvent(tid, event);
    },
    [appendInspectorEvent, queryClient],
  );

  const handleStreamFinished = useCallback(
    (tid: string, runId?: string) => {
      if (runId) useInspectorStore.getState().finishStream(tid, runId);
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(tid) });
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(tid) });
    },
    [queryClient],
  );

  const { sendMessage, resumeInterrupt, stopStreaming } = useChatStream({
    threadId,
    agentId: effectiveAgentId,
    kbIds: attachedKbIds,
    onSseEvent: handleSseEvent,
    onStreamFinished: handleStreamFinished,
  });

  async function handleCreateThread() {
    const created = await createThreadMutation.mutateAsync({});
    navigate(`/threads/${created.thread_id}`);
  }

  async function handleRenameThread(targetId: string, title: string) {
    await renameThreadMutation.mutateAsync({ thread_id: targetId, title });
  }

  async function handleDeleteThread(targetId: string) {
    await deleteThreadMutation.mutateAsync({ thread_id: targetId });
    if (targetId === threadId) {
      navigate('/');
    }
  }

  function handleSelectSection(section: WorkspaceSection) {
    if (section === 'knowledge') {
      navigate('/knowledge');
    } else if (threadId) {
      navigate(`/threads/${threadId}`);
    } else {
      navigate('/');
    }
  }

  function handleLogout() {
    resetChat();
    resetInspector();
    resetKnowledge();
    queryClient.clear();
    logout();
    navigate('/login', { replace: true });
  }

  const threads = Array.isArray(threadListQuery.data) ? threadListQuery.data : [];
  const activeThread = threads.find((t) => t.thread_id === threadId);

  return (
    <div className="flex h-full w-full overflow-hidden bg-[#fbfbfb]">
      <ThreadSidebar
        username={user?.username ?? '未知用户'}
        activeSection={activeSection}
        knowledgeCount={knowledgeBases.length}
        threads={threads}
        activeThreadId={threadId}
        isLoading={threadListQuery.isLoading}
        onSelectSection={handleSelectSection}
        onSelectThread={(id) => navigate(`/threads/${id}`)}
        onCreateThread={() => void handleCreateThread()}
        onRenameThread={(id, title) => void handleRenameThread(id, title)}
        onDeleteThread={(id) => void handleDeleteThread(id)}
        onLogout={handleLogout}
      />

      {activeSection === 'knowledge' ? (
        <KnowledgeWorkspace />
      ) : (
        <>
          <ChatView
            threadId={threadId}
            threadTitle={activeThread?.title}
            agents={agents}
            agentsLoading={agentListQuery.isLoading}
            agentsError={agentListQuery.isError}
            selectedAgentId={effectiveAgentId}
            knowledgeBases={knowledgeBases}
            attachedKbIds={attachedKbIds}
            onSelectAgent={setUserSelectedAgentId}
            onRetryAgents={() => void agentListQuery.refetch()}
            onToggleKnowledgeBase={(kbId) => {
              if (threadId) {
                toggleThreadAttachment(threadId, kbId);
              }
            }}
            onOpenKnowledgeWorkspace={() => navigate('/knowledge')}
            isInspectorOpen={isInspectorOpen}
            onToggleInspector={toggleInspector}
            onCreateFirstThread={() => void handleCreateThread()}
            onSendMessage={(content) => void sendMessage(content)}
            onResumeInterrupt={(interruptId, decision) =>
              void resumeInterrupt(interruptId, decision)
            }
            onStopStreaming={stopStreaming}
          />

          <InspectorDrawer
            threadId={threadId}
            serverState={stateQuery.data}
            isStateLoading={stateQuery.isFetching}
            onRefreshState={() => void stateQuery.refetch()}
          />
        </>
      )}
    </div>
  );
}
