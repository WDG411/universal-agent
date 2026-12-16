// 负责当前会话的历史、运行命令、挂载、模型覆盖、异步合规替换通知和诊断订阅。

import { lazy, Suspense, useCallback, useEffect, useMemo } from 'react';
import { toast } from 'sonner';
import { finishDiagnosticRun, useDiagnostics } from '@/features/diagnostics/controller';
import { useModelCatalog, useSetRoleBinding } from '@/features/models/api';
import type { KnowledgeBaseItem, ModelRole, ModelSelections } from '@/protocol/api';
import { decodeAgentSseEvent, type AgentSseEvent, type ResumeDecision } from '@/protocol/events';
import { useReconnectingSse } from '@/shared/hooks/useReconnectingSse';
import { useThreadMessages, useThreadState } from './api';
import { ChatView } from './components/ChatView';
import { DRAFT_THREAD_KEY, useKnowledgeStore } from './runtime/attachments';
import { useChatStore } from './runtime/store';
import { useThreadSyncFacade } from './runtime/threadSyncFacade';
import { useChatStream, type ChatStreamContext } from './runtime/useChatStream';

const InspectorDrawer = lazy(() =>
  import('@/features/diagnostics/components/InspectorDrawer').then((m) => ({ default: m.InspectorDrawer })),
);

const EMPTY_IDS: string[] = [];
const EMPTY_MODELS: ModelSelections = {};

interface ConversationWorkspaceProps {
  accountId?: number;
  threadId?: string;
  threadTitle?: string;
  knowledgeEnabled?: boolean;
  knowledgeBases: KnowledgeBaseItem[];
  onEnsureThread: () => Promise<string>;
  onOpenKnowledgeWorkspace: () => void;
}

export function ConversationWorkspace({
  accountId,
  threadId,
  threadTitle,
  knowledgeEnabled = true,
  knowledgeBases,
  onEnsureThread,
  onOpenKnowledgeWorkspace,
}: ConversationWorkspaceProps) {
  const syncFacade = useThreadSyncFacade();
  const catalogQuery = useModelCatalog();
  const { saveRole, isSaving } = useSetRoleBinding();
  const modelSelections = useMemo<ModelSelections>(() => {
    const options = catalogQuery.data?.role_options;
    if (!options) return EMPTY_MODELS;
    const selections: ModelSelections = {};
    for (const option of options) {
      if (option.default_model) selections[option.role] = option.default_model;
    }
    return selections;
  }, [catalogQuery.data?.role_options]);
  const { isInspectorOpen, toggleInspector, appendInspectorEvent } = useDiagnostics();
  const attachmentKey = threadId ?? DRAFT_THREAD_KEY;

  // 按会话保存挂载，避免切换会话后带上上一页选择。
  const rawAttachedKbIds = useKnowledgeStore((s) => {
    const ids = s.attachedByThread?.[attachmentKey];
    return Array.isArray(ids) ? ids : EMPTY_IDS;
  });
  // 同时核对服务端知识库清单，已删除、失去访问权或知识库总开关关闭时不会作为挂载提交。
  const attachedKbIds = useMemo(
    () => (knowledgeEnabled ? rawAttachedKbIds.filter((id) => knowledgeBases.some((kb) => kb.kb_id === id)) : EMPTY_IDS),
    [knowledgeBases, knowledgeEnabled, rawAttachedKbIds],
  );
  const toggleThreadAttachment = useKnowledgeStore((s) => s.toggleThreadAttachment);
  const migrateThreadAttachments = useKnowledgeStore((s) => s.migrateThreadAttachments);
  const hydrateThread = useChatStore((s) => s.hydrateThread);

  // 订阅用户级会话异步事件流：回复输出完即结束对话，后台合规审核判定违规后立刻推送到此通道并原地替换为违规卡片。
  useReconnectingSse({
    path: '/chat/events',
    onFrame: ({ event, data }, { resetBackoff }) => {
      if (event === 'ready') {
        resetBackoff();
        return;
      }
      const decoded = decodeAgentSseEvent(event, data);
      if (!decoded || decoded.event !== 'compliance_violation') return;
      const targetThreadId = decoded.data.thread_id;
      if (!targetThreadId) return;
      syncFacade.applyComplianceViolation(targetThreadId, decoded);
    },
  });

  // 收集已挂载知识库真实的索引模型，供前端提示不兼容的覆盖项。
  const attachedEmbeddingModels = useMemo(
    () => [
      ...new Set(
        knowledgeBases
          .filter((kb) => attachedKbIds.includes(kb.kb_id))
          .map((kb) => kb.config.embedding_model),
      ),
    ],
    [attachedKbIds, knowledgeBases],
  );
  const selectedEmbedding = modelSelections.embedding;
  // 显式向量模型与任一挂载索引不相容时，让检索使用对应索引的模型。
  const embeddingConflict = Boolean(
    selectedEmbedding && attachedEmbeddingModels.some((name) => name !== selectedEmbedding),
  );
  // 对话职责变更已直接写入服务端默认绑定；发送请求只携带显式单轮覆盖，让服务端解析最新默认职责并保留正常检索范围。
  const models = EMPTY_MODELS;

  // 读取可回放的用户历史。独立诊断快照只在检查器打开时主动查询。
  const messagesQuery = useThreadMessages(threadId);
  const stateQuery = useThreadState(threadId, isInspectorOpen);
  const { refetch: refetchThreadState } = stateQuery;

  useEffect(() => {
    // 刷新时把正文和未决人工卡片一起传入 reducer。
    if (threadId && messagesQuery.data) {
      hydrateThread(threadId, messagesQuery.data);
    }
  }, [hydrateThread, messagesQuery.data, threadId]);

  // 标题事件更新会话列表，诊断观察同时接收可记录的运行事件。
  const handleSseEvent = useCallback(
    (tid: string, event: AgentSseEvent, context: ChatStreamContext) => {
      if (event.event === 'thread_title' && event.data.thread_id === tid) {
        syncFacade.invalidateThreadList();
      }
      appendInspectorEvent(tid, event, context.prompt, context.kind === 'resume' ? context.interruptId : undefined);
    },
    [appendInspectorEvent, syncFacade],
  );

  // 收尾合并调试分片，然后以服务端历史与状态收敛本地运行视图。
  const handleStreamFinished = useCallback(
    (tid: string, runId?: string) => {
      if (runId) finishDiagnosticRun(tid, runId);
      syncFacade.invalidateThreadAll(tid);
    },
    [syncFacade],
  );

  const ensureThreadWithAttachments = useCallback(async () => {
    const createdId = await onEnsureThread();
    migrateThreadAttachments(DRAFT_THREAD_KEY, createdId);
    return createdId;
  }, [migrateThreadAttachments, onEnsureThread]);

  const { sendMessage, resumeInterrupt, stopStreaming } = useChatStream({
    threadId,
    kbIds: attachedKbIds,
    models,
    ensureThread: ensureThreadWithAttachments,
    onSseEvent: handleSseEvent,
    onStreamFinished: handleStreamFinished,
  });

  const handleSelectModel = useCallback(
    (role: ModelRole, model: string) => {
      saveRole({ role, model_id: model }, {
        onError: (error) => toast.error(error.message),
      });
    },
    [saveRole],
  );

  const handleToggleKnowledgeBase = useCallback(
    (kbId: string) => {
      toggleThreadAttachment(attachmentKey, kbId);
    },
    [attachmentKey, toggleThreadAttachment],
  );

  const handleSendMessage = useCallback(
    (content: string) => {
      void sendMessage(content);
    },
    [sendMessage],
  );

  const handleResumeInterrupt = useCallback(
    (interruptId: string, decision: ResumeDecision) => {
      void resumeInterrupt(interruptId, decision);
    },
    [resumeInterrupt],
  );

  const handleRefreshState = useCallback(() => {
    void refetchThreadState();
  }, [refetchThreadState]);

  return (
    <>
      <ChatView
        accountId={accountId}
        threadId={threadId}
        threadTitle={threadTitle}
        models={modelSelections}
        modelPreferencesPending={catalogQuery.isPending || isSaving}
        attachedEmbeddingModels={attachedEmbeddingModels}
        embeddingConflict={embeddingConflict}
        knowledgeEnabled={knowledgeEnabled}
        knowledgeBases={knowledgeBases}
        attachedKbIds={attachedKbIds}
        onSelectModel={handleSelectModel}
        onToggleKnowledgeBase={handleToggleKnowledgeBase}
        onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace}
        isInspectorOpen={isInspectorOpen}
        onToggleInspector={toggleInspector}
        onSendMessage={handleSendMessage}
        onResumeInterrupt={handleResumeInterrupt}
        onStopStreaming={stopStreaming}
        onEnsureThread={ensureThreadWithAttachments}
      />

      {isInspectorOpen && (
        <Suspense fallback={null}>
          <InspectorDrawer
            threadId={threadId}
            serverState={stateQuery.data}
            isStateLoading={stateQuery.isFetching}
            onRefreshState={handleRefreshState}
          />
        </Suspense>
      )}
    </>
  );
}
