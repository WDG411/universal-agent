// 负责当前会话的历史、运行命令、挂载、模型覆盖和诊断订阅。

import { useCallback, useEffect, useMemo } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { InspectorDrawer } from '@/features/diagnostics/components/InspectorDrawer';
import { finishDiagnosticRun, useDiagnostics } from '@/features/diagnostics/controller';
import type { KnowledgeBaseItem } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';
import { threadQueryKeys, useThreadMessages, useThreadState } from './api';
import { ChatView } from './components/ChatView';
import { useKnowledgeStore } from './runtime/attachments';
import { useChatStore } from './runtime/store';
import { useChatStream } from './runtime/useChatStream';

const EMPTY_IDS: string[] = [];
const ORCHESTRATOR_ID = 'default';

interface ConversationWorkspaceProps {
  threadId?: string;
  threadTitle?: string;
  knowledgeBases: KnowledgeBaseItem[];
  onCreateFirstThread: () => void;
  onOpenKnowledgeWorkspace: () => void;
}

export function ConversationWorkspace({
  threadId, threadTitle, knowledgeBases, onCreateFirstThread, onOpenKnowledgeWorkspace,
}: ConversationWorkspaceProps) {
  const queryClient = useQueryClient();
  const modelSelections = useChatStore((s) => s.modelSelections);
  const selectModel = useChatStore((s) => s.selectModel);
  const { isInspectorOpen, toggleInspector, appendInspectorEvent } = useDiagnostics();
  // 保存的挂载与最新可访问知识库取交集，避免请求引用已删除的库。
  const rawAttachedKbIds = useKnowledgeStore((s) => {
    const ids = threadId ? s.attachedByThread?.[threadId] : undefined;
    return Array.isArray(ids) ? ids : EMPTY_IDS;
  });
  const attachedKbIds = useMemo(
    () => rawAttachedKbIds.filter((id) => knowledgeBases.some((kb) => kb.kb_id === id)),
    [knowledgeBases, rawAttachedKbIds],
  );
  const toggleThreadAttachment = useKnowledgeStore((s) => s.toggleThreadAttachment);

  const hydrateThread = useChatStore((s) => s.hydrateThread);

  const attachedEmbeddingModels = [...new Set(knowledgeBases
    .filter((kb) => attachedKbIds.includes(kb.kb_id))
    .map((kb) => kb.config.embedding_model))];
  const selectedEmbedding = modelSelections.embedding;
  // 显式向量模型与任一挂载索引不相容时，让检索使用对应索引的模型。
  const embeddingConflict = Boolean(
    selectedEmbedding && attachedEmbeddingModels.some((name) => name !== selectedEmbedding),
  );
  const models = { ...modelSelections };
  if (embeddingConflict) delete models.embedding;

  // 读取可回放的用户历史。独立诊断快照只在检查器打开时主动查询。
  const messagesQuery = useThreadMessages(threadId, ORCHESTRATOR_ID);
  const stateQuery = useThreadState(threadId, ORCHESTRATOR_ID, isInspectorOpen);

  useEffect(() => {
    if (threadId && messagesQuery.data) {
      hydrateThread(threadId, messagesQuery.data);
    }
  }, [hydrateThread, messagesQuery.data, threadId]);

  // 标题事件更新会话列表，诊断观察同时接收可记录的运行事件。
  const handleSseEvent = useCallback(
    (tid: string, event: AgentSseEvent) => {
      if (event.event === 'thread_title' && event.data.thread_id === tid) {
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
      }
      appendInspectorEvent(tid, event);
    },
    [appendInspectorEvent, queryClient],
  );

  // 收尾合并调试分片，然后以服务端历史与状态收敛本地运行视图。
  const handleStreamFinished = useCallback(
    (tid: string, runId?: string) => {
      if (runId) finishDiagnosticRun(tid, runId);
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(tid) });
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(tid) });
    },
    [queryClient],
  );

  const { sendMessage, resumeInterrupt, stopStreaming } = useChatStream({
    threadId,
    agentId: ORCHESTRATOR_ID,
    kbIds: attachedKbIds,
    models,
    onSseEvent: handleSseEvent,
    onStreamFinished: handleStreamFinished,
  });

  return (
    <>
    <ChatView
      threadId={threadId}
      threadTitle={threadTitle}
      models={models}
      attachedEmbeddingModels={attachedEmbeddingModels}
      embeddingConflict={embeddingConflict}
      knowledgeBases={knowledgeBases}
      attachedKbIds={attachedKbIds}
      onSelectModel={selectModel}
      onToggleKnowledgeBase={(kbId) => {
        if (threadId) {
          toggleThreadAttachment(threadId, kbId);
        }
      }}
      onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace}
      isInspectorOpen={isInspectorOpen}
      onToggleInspector={toggleInspector}
      onCreateFirstThread={onCreateFirstThread}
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
  );
}
