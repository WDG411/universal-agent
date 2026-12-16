// 组合会话标题、流式历史分区与细粒度订阅的底部交互区，隔离逐 Token 重渲染边界。

import { memo, useCallback, useEffect, useMemo, useRef, type MutableRefObject } from 'react';
import {
  ArrowUpRight,
  BookOpen,
  Compass,
  Cpu,
  Database,
  PanelRight,
} from 'lucide-react';
import { AnimatePresence } from 'motion/react';
import type { ResumeDecision } from '@/protocol/events';
import { NodeStatusBar } from '@/features/conversations/execution/components/NodeStatusBar';
import { HitlInterruptRenderer } from '@/features/conversations/hitl/registry';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { ThemeToggleButton } from '@/shared/components/ui/ThemeToggleButton';
import { cn } from '@/shared/lib/cn';
import { EMPTY_THREAD_RUNTIME } from '../runtime/reducer';
import { useChatStore } from '../runtime/store';
import { groupTurns, isAnswer } from '../turns';
import { VoiceControls } from '../voice/VoiceControls';
import { ChatComposer, type ComposerOptions } from './ChatComposer';
import { ConversationHistory } from './ConversationHistory';
import { ConversationNavigator, type ConversationNavigatorItem } from './ConversationNavigator';
import { useConversationScroll } from './useConversationScroll';

interface ChatViewProps extends ComposerOptions {
  accountId?: number;
  threadId?: string;
  threadTitle?: string;
  isInspectorOpen: boolean;
  onToggleInspector: () => void;
  onResumeInterrupt: (interruptId: string, decision: ResumeDecision) => void;
  onEnsureThread: () => Promise<string>;
}

const ORCHESTRATOR_PROMPTS = [
  {
    icon: Cpu,
    label: '架构选型',
    text: '对比同步阻塞与异步事件循环的适用场景，给出选型建议',
  },
  {
    icon: Compass,
    label: '交互规划',
    text: '帮我规划一个周末两日游方案，先问问我的偏好',
  },
  {
    icon: BookOpen,
    label: '知识检索',
    text: '检索架构规范库中关于 SSE 事件与 HITL 恢复的约定',
  },
] as const;

interface ConversationStreamPaneProps {
  accountId?: number;
  threadId?: string;
  kbNameMap: Map<string, string>;
  onSendMessage: (content: string) => void;
  followLatestReplyRef: MutableRefObject<() => void>;
}

const ConversationStreamPane = memo(function ConversationStreamPane({
  accountId,
  threadId,
  kbNameMap,
  onSendMessage,
  followLatestReplyRef,
}: ConversationStreamPaneProps) {
  const runtime = useChatStore((state) =>
    threadId ? (state.byThread[threadId] ?? EMPTY_THREAD_RUNTIME) : EMPTY_THREAD_RUNTIME,
  );

  const turns = useMemo(() => groupTurns(runtime.messages), [runtime.messages]);
  const navigatorItems = useMemo(
    () =>
      turns.flatMap<ConversationNavigatorItem>(({ user, replies }) =>
        user
          ? [{
              id: user.id,
              question: user.content.slice(0, 240),
              answer: replies.find(isAnswer)?.content.slice(0, 480),
              bookmarkable: !user.id.startsWith('local-user-'),
            }]
          : [],
      ),
    [turns],
  );
  const showNavigator = Boolean(threadId && navigatorItems.length > 1);
  const { viewportRef, activeTurnId, onHistoryScroll, navigateToTurn, followLatestReply } =
    useConversationScroll(threadId, runtime);

  useEffect(() => {
    followLatestReplyRef.current = followLatestReply;
  }, [followLatestReply, followLatestReplyRef]);

  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;

  return (
    <div className="relative flex min-h-0 flex-1 bg-background">
      <div
        ref={viewportRef}
        onScroll={onHistoryScroll}
        className={cn(
          'min-w-0 flex-1 overflow-y-auto px-3.5 pt-4 pb-6 sm:px-5 sm:pt-6 sm:pb-8',
          showNavigator && 'pl-11',
        )}
      >
        <div className="mx-auto max-w-3xl">
          {runtime.messages.length === 0 && !isStreaming && (
            <div className="animate-fade-up pt-10 pb-6">
              <div className="mb-8 flex flex-col items-center text-center">
                <BrandLogo size="md" />
                <h3 className="font-headline mt-4 text-xl font-semibold tracking-tight text-on-surface">
                  开始一段新对话
                </h3>
                <p className="mt-1.5 max-w-md text-xs leading-relaxed text-on-surface-variant">
                  在下方输入框直接提问，或点击推荐示例快速体验多职责编排与知识库检索
                </p>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                {ORCHESTRATOR_PROMPTS.map(({ icon: Icon, label, text }) => (
                  <button
                    key={text}
                    type="button"
                    onClick={() => { if (!isInterrupted) onSendMessage(text); }}
                    className="group flex cursor-pointer flex-col justify-between rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 text-left shadow-subtle transition-all duration-150 hover:border-primary/50 hover:shadow-float dark:bg-surface-container-low"
                  >
                    <div>
                      <span className="mb-2.5 inline-flex items-center gap-1.5 rounded-full bg-surface-container px-2.5 py-0.5 text-[11px] font-medium text-on-surface-variant transition-colors group-hover:bg-primary/14 group-hover:text-primary">
                        <Icon className="h-3 w-3" />
                        {label}
                      </span>
                      <span className="block text-xs leading-relaxed text-on-surface-variant group-hover:text-on-surface">
                        {text}
                      </span>
                    </div>
                    <span className="mt-3.5 flex items-center justify-end text-on-surface-variant/50 transition-all group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-primary">
                      <ArrowUpRight className="h-3.5 w-3.5" />
                    </span>
                  </button>
                ))}
              </div>
            </div>
          )}

          {threadId && (
            <ConversationHistory key={threadId} runtime={runtime} turns={turns} kbNameMap={kbNameMap} />
          )}
        </div>
      </div>
      {showNavigator && threadId && (
        <div className="pointer-events-none absolute inset-y-2 left-1 z-10 flex items-center">
          <ConversationNavigator
            items={navigatorItems}
            activeId={navigatorItems.some((item) => item.id === activeTurnId) ? activeTurnId : navigatorItems.at(-1)?.id}
            onNavigate={navigateToTurn}
            threadId={threadId}
            accountId={accountId}
          />
        </div>
      )}
    </div>
  );
});

interface ChatFooterPaneProps extends ComposerOptions {
  accountId?: number;
  threadId?: string;
  onResumeInterrupt: (interruptId: string, decision: ResumeDecision) => void;
  onEnsureThread: () => Promise<string>;
  onFollowLatestReply: () => void;
}

const ChatFooterPane = memo(function ChatFooterPane({
  accountId,
  threadId,
  models,
  modelPreferencesPending,
  attachedEmbeddingModels,
  embeddingConflict,
  knowledgeEnabled = true,
  knowledgeBases,
  attachedKbIds,
  onSelectModel,
  onToggleKnowledgeBase,
  onOpenKnowledgeWorkspace,
  onSendMessage,
  onResumeInterrupt,
  onStopStreaming,
  onEnsureThread,
  onFollowLatestReply,
}: ChatFooterPaneProps) {
  const status = useChatStore((state) =>
    threadId ? (state.byThread[threadId]?.status ?? EMPTY_THREAD_RUNTIME.status) : EMPTY_THREAD_RUNTIME.status,
  );
  const pendingInterrupt = useChatStore((state) =>
    threadId ? (state.byThread[threadId]?.pendingInterrupt ?? null) : null,
  );
  const activeNode = useChatStore((state) =>
    threadId ? (state.byThread[threadId]?.activeTasks.at(-1)?.node ?? null) : null,
  );
  const requestActive = useChatStore((state) => Boolean(threadId && state.activeRequestThreads[threadId]));

  const isStreaming = status === 'streaming';
  const isInterrupted = pendingInterrupt !== null;

  return (
    <div className="shrink-0 bg-gradient-to-t from-background via-background to-transparent px-2.5 pt-1 pb-[max(0.625rem,env(safe-area-inset-bottom))] sm:px-5 sm:pb-4">
      <NodeStatusBar activeNode={activeNode} status={status} />

      <div className="mx-auto max-w-3xl">
        <AnimatePresence mode="wait" initial={false}>
          {pendingInterrupt && (
            <HitlInterruptRenderer
              key={pendingInterrupt.interrupt_id}
              interrupt={pendingInterrupt}
              disabled={requestActive}
              onSubmit={(decision) => {
                onFollowLatestReply();
                onResumeInterrupt(pendingInterrupt.interrupt_id, decision);
              }}
            />
          )}
        </AnimatePresence>
        <ChatComposer
          models={models}
          modelPreferencesPending={modelPreferencesPending}
          attachedEmbeddingModels={attachedEmbeddingModels}
          embeddingConflict={embeddingConflict}
          knowledgeEnabled={knowledgeEnabled}
          knowledgeBases={knowledgeBases}
          attachedKbIds={attachedKbIds}
          onSelectModel={onSelectModel}
          onToggleKnowledgeBase={onToggleKnowledgeBase}
          onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace}
          onSendMessage={onSendMessage}
          onStopStreaming={onStopStreaming}
          onFocusInput={onFollowLatestReply}
          isStreaming={isStreaming}
          isInterrupted={isInterrupted}
          voiceControls={accountId !== undefined && (
            <VoiceControls
              key={accountId}
              accountId={accountId}
              threadId={threadId}
              kbIds={attachedKbIds}
              models={models}
              busy={requestActive || isStreaming || isInterrupted}
              onEnsureThread={onEnsureThread}
            />
          )}
        />
      </div>
    </div>
  );
});

export function ChatView({
  accountId,
  threadId,
  threadTitle,
  models,
  modelPreferencesPending,
  attachedEmbeddingModels,
  embeddingConflict,
  knowledgeEnabled = true,
  knowledgeBases = [],
  attachedKbIds = [],
  onSelectModel,
  onToggleKnowledgeBase,
  onOpenKnowledgeWorkspace,
  isInspectorOpen,
  onToggleInspector,
  onSendMessage,
  onResumeInterrupt,
  onStopStreaming,
  onEnsureThread,
}: ChatViewProps) {
  const followLatestReplyRef = useRef<() => void>(() => {});

  const handleFollowLatestReply = useCallback(() => {
    followLatestReplyRef.current();
  }, []);

  const sendMessage = useCallback((content: string) => {
    followLatestReplyRef.current();
    onSendMessage(content);
  }, [onSendMessage]);

  const kbNameMap = useMemo(
    () => new Map(knowledgeBases.map((kb) => [kb.kb_id, kb.name])),
    [knowledgeBases],
  );

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col bg-background">
      {/* 仅桌面端展示会话顶栏；移动端由 AppLayout 顶栏统一承载 */}
      <header className="hidden h-14 shrink-0 items-center justify-between gap-2 border-b border-outline-variant bg-surface-container-lowest/90 px-5 backdrop-blur-md md:flex dark:bg-surface-container-low/90">
        <div className="flex min-w-0 items-center gap-2.5">
          <h2 className="font-headline truncate text-[15px] font-semibold tracking-tight text-on-surface">
            {threadTitle ?? '新对话'}
          </h2>
          {attachedKbIds.length > 0 && (
            <span className="inline-flex items-center gap-1 rounded-full border border-outline-variant bg-surface-container px-2.5 py-0.5 text-[11px] font-medium text-on-surface-variant">
              <Database className="size-3 text-primary" />
              已挂载 {attachedKbIds.length} 个知识库
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <ThemeToggleButton className="size-8" />
          <button
            type="button"
            onClick={onToggleInspector}
            title={isInspectorOpen ? '收起右侧面板' : '展开右侧面板'}
            aria-label={isInspectorOpen ? '收起右侧面板' : '展开右侧面板'}
            aria-expanded={isInspectorOpen}
            className={cn(
              'inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full border transition-colors active:scale-95',
              isInspectorOpen
                ? 'border-primary/30 bg-primary/14 text-primary hover:bg-primary/20'
                : 'border-outline-variant/70 bg-surface-container-low text-on-surface-variant hover:bg-surface-container-high hover:text-on-surface',
            )}
          >
            <PanelRight className="size-4" />
          </button>
        </div>
      </header>

      <ConversationStreamPane
        accountId={accountId}
        threadId={threadId}
        kbNameMap={kbNameMap}
        onSendMessage={sendMessage}
        followLatestReplyRef={followLatestReplyRef}
      />

      <ChatFooterPane
        accountId={accountId}
        threadId={threadId}
        models={models}
        modelPreferencesPending={modelPreferencesPending}
        attachedEmbeddingModels={attachedEmbeddingModels}
        embeddingConflict={embeddingConflict}
        knowledgeEnabled={knowledgeEnabled}
        knowledgeBases={knowledgeBases}
        attachedKbIds={attachedKbIds}
        onSelectModel={onSelectModel}
        onToggleKnowledgeBase={onToggleKnowledgeBase}
        onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace}
        onSendMessage={sendMessage}
        onResumeInterrupt={onResumeInterrupt}
        onStopStreaming={onStopStreaming}
        onEnsureThread={onEnsureThread}
        onFollowLatestReply={handleFollowLatestReply}
      />
    </section>
  );
}
