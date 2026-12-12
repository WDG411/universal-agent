// 负责当前会话的历史、运行命令、挂载、模型覆盖、异步合规替换通知和诊断订阅。

import { useCallback, useEffect, useMemo } from 'react';  // 使用 React 的状态和生命周期能力。
import { useQueryClient } from '@tanstack/react-query';  // 管理服务端数据缓存、查询和变更。
import { toast } from 'sonner';
import { InspectorDrawer } from '@/features/diagnostics/components/InspectorDrawer';  // 引入 @/features/diagnostics/components/InspectorDrawer 提供的能力。
import { finishDiagnosticRun, useDiagnostics } from '@/features/diagnostics/controller';  // 引入 @/features/diagnostics/controller 提供的能力。
import { useModelCatalog, useSetRoleBinding } from '@/features/models/api';
import type { KnowledgeBaseItem, ModelSelections } from '@/protocol/api';
import { decodeAgentSseEvent, type AgentSseEvent } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { ApiError } from '@/shared/api/http';
import { resumeSseStream } from '@/shared/api/sse';
import { SessionChangedError } from '@/shared/api/token';
import { threadQueryKeys, useThreadMessages, useThreadState } from './api';  // 引入 ./api 提供的能力。
import { ChatView } from './components/ChatView';  // 引入 ./components/ChatView 提供的能力。
import { DRAFT_THREAD_KEY, useKnowledgeStore } from './runtime/attachments';  // 引入 ./runtime/attachments 提供的能力。
import { useChatStore } from './runtime/store';  // 引入 ./runtime/store 提供的能力。
import { useChatStream, type ChatStreamContext } from './runtime/useChatStream';

const EMPTY_IDS: string[] = [];  // 计算或保存 EMPTY_IDS。
const EMPTY_MODELS: ModelSelections = {};

interface ConversationWorkspaceProps {  // 定义 ConversationWorkspaceProps 所使用的字段或可选类型。
  accountId?: number;
  threadId?: string;  // 提供 threadId 的值或类型约束。
  threadTitle?: string;  // 提供 threadTitle 的值或类型约束。
  knowledgeBases: KnowledgeBaseItem[];  // 提供 knowledgeBases 的值或类型约束。
  onEnsureThread: () => Promise<string>;
  onOpenKnowledgeWorkspace: () => void;  // 将 onOpenKnowledgeWorkspace 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function ConversationWorkspace({  // 声明 ConversationWorkspace 的调用入口及其输入约定。
  accountId, threadId, threadTitle, knowledgeBases, onEnsureThread, onOpenKnowledgeWorkspace,  // 补全当前数据结构或表达式的这一项。
}: ConversationWorkspaceProps) {  // 补全当前数据结构或表达式的这一项。
  // 运行结束后通过同一个缓存实例刷新会话、历史和诊断查询。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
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
  const { isInspectorOpen, toggleInspector, appendInspectorEvent } = useDiagnostics();  // 补全当前数据结构或表达式的这一项。
  const attachmentKey = threadId ?? DRAFT_THREAD_KEY;
  // 保存的挂载与最新可访问知识库取交集，避免请求引用已删除的库。
  // 按会话保存挂载，避免切换会话后带上上一页选择。
  const rawAttachedKbIds = useKnowledgeStore((s) => {  // 从 Hook 取得并跟踪 rawAttachedKbIds。
    const ids = s.attachedByThread?.[attachmentKey];  // 计算或保存 ids。
    return Array.isArray(ids) ? ids : EMPTY_IDS;  // 以当前分支的结果结束本步骤。
  });  // 结束或衔接当前声明、表达式或组件参数。
  // 同时核对服务端知识库清单，已删除或失去访问权的 ID 不会作为挂载提交。
  const attachedKbIds = useMemo(  // 从 Hook 取得并跟踪 attachedKbIds。
    () => rawAttachedKbIds.filter((id) => knowledgeBases.some((kb) => kb.kb_id === id)),  // 补全当前数据结构或表达式的这一项。
    [knowledgeBases, rawAttachedKbIds],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。
  const toggleThreadAttachment = useKnowledgeStore((s) => s.toggleThreadAttachment);  // 从 Hook 取得并跟踪 toggleThreadAttachment。
  const migrateThreadAttachments = useKnowledgeStore((s) => s.migrateThreadAttachments);

  const hydrateThread = useChatStore((s) => s.hydrateThread);  // 从 Hook 取得并跟踪 hydrateThread。
  const dispatchEvent = useChatStore((s) => s.dispatchEvent);

  // 订阅用户级会话异步事件流：回复输出完即结束对话，后台合规审核判定违规后立刻推送到此通道并原地替换为违规卡片。
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    let retry = 1000;
    let timer: ReturnType<typeof setTimeout>;

    async function connect() {
      try {
        await resumeSseStream({
          path: '/chat/events',
          signal,
          onFrame: ({ event, data }) => {
            if (event === 'ready') {
              retry = 1000;
              return;
            }
            const decoded = decodeAgentSseEvent(event, data);
            if (!decoded || decoded.event !== 'compliance_violation') return;
            const targetThreadId = decoded.data.thread_id;
            if (!targetThreadId) return;
            dispatchEvent(targetThreadId, decoded);
            void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(targetThreadId) });
            void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(targetThreadId) });
          },
        });
      } catch (error) {
        if (error instanceof SessionChangedError) return;
        if (error instanceof ApiError && error.status >= 400 && error.status < 500 && error.status !== 408 && error.status !== 429) return;
      }
      if (signal.aborted) return;
      timer = setTimeout(() => void connect(), retry);
      retry = Math.min(retry * 2, 30_000);
    }

    void connect();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [dispatchEvent, queryClient]);

  // 收集已挂载知识库真实的索引模型，供前端提示不兼容的覆盖项。
  const attachedEmbeddingModels = [...new Set(knowledgeBases  // 计算或保存 attachedEmbeddingModels。
    .filter((kb) => attachedKbIds.includes(kb.kb_id))  // 执行 .filter，更新或消费当前数据。
    .map((kb) => kb.config.embedding_model))];  // 执行 .map，更新或消费当前数据。
  const selectedEmbedding = modelSelections.embedding;  // 计算或保存 selectedEmbedding。
  // 显式向量模型与任一挂载索引不相容时，让检索使用对应索引的模型。
  const embeddingConflict = Boolean(  // 计算或保存 embeddingConflict。
    selectedEmbedding && attachedEmbeddingModels.some((name) => name !== selectedEmbedding),  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。
  // 对话职责变更已直接写入服务端默认绑定；发送请求只携带显式单轮覆盖，让服务端解析最新默认职责并保留正常检索范围。
  const models = EMPTY_MODELS;

  // 读取可回放的用户历史。独立诊断快照只在检查器打开时主动查询。
  // 对话和诊断只用会话 ID 定位同一个执行图的状态。
  const messagesQuery = useThreadMessages(threadId);  // 从 Hook 取得并跟踪 messagesQuery。
  const stateQuery = useThreadState(threadId, isInspectorOpen);  // 从 Hook 取得并跟踪 stateQuery。

  useEffect(() => {  // 执行 useEffect，更新或消费当前数据。
    // 刷新时把正文和未决人工卡片一起传入 reducer。
    if (threadId && messagesQuery.data) {  // 仅在当前条件满足时执行后续逻辑。
      hydrateThread(threadId, messagesQuery.data);  // 执行 hydrateThread，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }, [hydrateThread, messagesQuery.data, threadId]);  // 补全当前数据结构或表达式的这一项。

  // 标题事件更新会话列表，诊断观察同时接收可记录的运行事件。
  const handleSseEvent = useCallback(  // 从 Hook 取得并跟踪 handleSseEvent。
    (tid: string, event: AgentSseEvent, context: ChatStreamContext) => {
      if (event.event === 'thread_title' && event.data.thread_id === tid) {  // 仅在当前条件满足时执行后续逻辑。
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
      }  // 结束或衔接当前声明、表达式或组件参数。
      appendInspectorEvent(tid, event, context.prompt, context.kind === 'resume' ? context.interruptId : undefined);
    },  // 结束或衔接当前声明、表达式或组件参数。
    [appendInspectorEvent, queryClient],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  // 收尾合并调试分片，然后以服务端历史与状态收敛本地运行视图。
  const handleStreamFinished = useCallback(  // 从 Hook 取得并跟踪 handleStreamFinished。
    (tid: string, runId?: string) => {  // 补全当前数据结构或表达式的这一项。
      // 只有收到 run_start 的流才有真正的 run ID，短连接失败没有独立历史条目。
      if (runId) finishDiagnosticRun(tid, runId);  // 仅在当前条件满足时执行后续逻辑。
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });  // 补全当前数据结构或表达式的这一项。
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(tid) });  // 补全当前数据结构或表达式的这一项。
      void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(tid) });  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
    [queryClient],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  const ensureThreadWithAttachments = useCallback(async () => {
    const createdId = await onEnsureThread();
    migrateThreadAttachments(DRAFT_THREAD_KEY, createdId);
    return createdId;
  }, [migrateThreadAttachments, onEnsureThread]);

  const { sendMessage, resumeInterrupt, stopStreaming } = useChatStream({  // 补全当前数据结构或表达式的这一项。
    threadId,  // 补全当前数据结构或表达式的这一项。
    kbIds: attachedKbIds,  // 提供 kbIds 的值或类型约束。
    models,  // 补全当前数据结构或表达式的这一项。
    ensureThread: ensureThreadWithAttachments,
    onSseEvent: handleSseEvent,  // 将 onSseEvent 交给此控件处理交互。
    onStreamFinished: handleStreamFinished,  // 将 onStreamFinished 交给此控件处理交互。
  });  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
    <ChatView /* 渲染 ChatView 组件或元素。 */
      accountId={accountId}
      threadId={threadId} /* 提供 threadId 的值或类型约束。 */
      threadTitle={threadTitle} /* 提供 threadTitle 的值或类型约束。 */
      models={modelSelections}
      modelPreferencesPending={catalogQuery.isPending || isSaving}
      attachedEmbeddingModels={attachedEmbeddingModels} /* 提供 attachedEmbeddingModels 的值或类型约束。 */
      embeddingConflict={embeddingConflict} /* 提供 embeddingConflict 的值或类型约束。 */
      knowledgeBases={knowledgeBases} /* 提供 knowledgeBases 的值或类型约束。 */
      attachedKbIds={attachedKbIds} /* 提供 attachedKbIds 的值或类型约束。 */
      onSelectModel={(role, model) => {
        saveRole({ role, model_id: model }, {
          onError: (error) => toast.error(error.message),
        });
      }}
      onToggleKnowledgeBase={(kbId) => {  // 将 onToggleKnowledgeBase 交给此控件处理交互。
        toggleThreadAttachment(attachmentKey, kbId);  // 执行 toggleThreadAttachment，更新或消费当前数据。
      }} /* 结束或衔接当前声明、表达式或组件参数。 */
      onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace} /* 将 onOpenKnowledgeWorkspace 交给此控件处理交互。 */
      isInspectorOpen={isInspectorOpen} /* 提供 isInspectorOpen 的值或类型约束。 */
      onToggleInspector={toggleInspector} /* 将 onToggleInspector 交给此控件处理交互。 */
      onSendMessage={(content, options) => void sendMessage(content, options)} /* 支持语音模式切入独立语音图。 */
      onResumeInterrupt={(interruptId, decision) =>  // 将 onResumeInterrupt 交给此控件处理交互。
        void resumeInterrupt(interruptId, decision)  // 补全当前数据结构或表达式的这一项。
      } /* 结束或衔接当前声明、表达式或组件参数。 */
      onStopStreaming={stopStreaming} /* 将 onStopStreaming 交给此控件处理交互。 */
      onEnsureThread={ensureThreadWithAttachments}
    />{/* 结束或衔接当前声明、表达式或组件参数。 */}

    <InspectorDrawer /* 渲染 InspectorDrawer 组件或元素。 */
      threadId={threadId} /* 提供 threadId 的值或类型约束。 */
      serverState={stateQuery.data} /* 提供 serverState 的值或类型约束。 */
      isStateLoading={stateQuery.isFetching} /* 提供 isStateLoading 的值或类型约束。 */
      onRefreshState={() => void stateQuery.refetch()} /* 将 onRefreshState 交给此控件处理交互。 */
    />{/* 结束或衔接当前声明、表达式或组件参数。 */}
    </>  // 结束当前 JSX 片段。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
