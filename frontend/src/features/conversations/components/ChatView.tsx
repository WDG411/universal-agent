// 组合会话标题、历史、人工输入卡片和输入框。运行数据由会话状态仓库提供。

import { useEffect, useMemo } from 'react';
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
import { cn } from '@/shared/lib/cn';
import { KEYBOARD_RESIZE_EVENT, type KeyboardResizeDetail } from '@/shared/lib/visualViewport';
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

export function ChatView({
  accountId,
  threadId,
  threadTitle,
  models,
  modelPreferencesPending,
  attachedEmbeddingModels,
  embeddingConflict,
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
}: ChatViewProps) {
  const runtime = useChatStore((state) =>
    threadId ? (state.byThread[threadId] ?? EMPTY_THREAD_RUNTIME) : EMPTY_THREAD_RUNTIME,
  );

  const requestActive = useChatStore((state) => Boolean(threadId && state.controllers[threadId]));

  const turns = useMemo(() => groupTurns(runtime.messages), [runtime.messages]);
  const navigatorItems = useMemo(() => turns.flatMap<ConversationNavigatorItem>(({ user, replies }) =>
    user ? [{
      id: user.id,
      question: user.content.slice(0, 240),
      answer: replies.find(isAnswer)?.content.slice(0, 480),
      bookmarkable: !user.id.startsWith('local-user-'),
    }] : [],
  ), [turns]);
  const showNavigator = Boolean(threadId && navigatorItems.length > 1);
  const { viewportRef, activeTurnId, onHistoryScroll, navigateToTurn, followLatestReply } =
    useConversationScroll(threadId, runtime);

  // 软键盘弹起引发视口整体平滑上移时，同步将对话内容平滑滚至底部，使最新回复紧贴输入框上方。
  useEffect(() => {
    const handleKeyboardResize = (event: Event) => {
      const detail = (event as CustomEvent<KeyboardResizeDetail>).detail;
      if (!detail?.open) return;
      const el = viewportRef.current;
      if (!el) return;
      window.requestAnimationFrame(() => {
        el.scrollTo({ top: el.scrollHeight, behavior: 'smooth' });
      });
    };
    window.addEventListener(KEYBOARD_RESIZE_EVENT, handleKeyboardResize);
    return () => window.removeEventListener(KEYBOARD_RESIZE_EVENT, handleKeyboardResize);
  }, [viewportRef]);

  function sendMessage(content: string) {
    followLatestReply();
    onSendMessage(content);
  }

  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;
  const kbNameMap = new Map(knowledgeBases.map((kb) => [kb.kb_id, kb.name]));

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col bg-white">
      <header className="flex h-10 shrink-0 items-center justify-between gap-2 border-b border-slate-200/80 bg-white/90 px-3 backdrop-blur-md md:h-14 md:px-5">
        <div className="flex min-w-0 items-center gap-2.5">
          {/* 移动端顶栏已展示会话标题，此处隐藏避免双标题占用纵深 */}
          <h2 className="hidden truncate text-sm font-semibold tracking-tight text-slate-950 md:block">
            {threadTitle ?? '新对话'}
          </h2>
          {attachedKbIds.length > 0 && (
            <span className="inline-flex items-center gap-1 rounded-md border border-slate-200/90 bg-slate-50 px-2 py-0.5 text-[11px] font-medium text-slate-600">
              <Database className="size-3 text-slate-400" />
              已挂载 {attachedKbIds.length} 个知识库
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <button
            type="button"
            onClick={onToggleInspector}
            title={isInspectorOpen ? '收起调试面板' : '展开调试面板'}
            aria-expanded={isInspectorOpen}
            className={cn(
              'inline-flex h-7 shrink-0 cursor-pointer items-center gap-1.5 rounded-full px-2.5 text-xs font-medium transition-colors active:scale-95 md:h-8 md:px-3',
              isInspectorOpen
                ? 'bg-[#1D4ED8] text-white hover:bg-[#2563EB]'
                : 'bg-[#F1F5F9] text-[#475569] hover:bg-[#E2E8F0] hover:text-[#0F172A]',
            )}
          >
            <PanelRight className="size-3.5" />
            <span>SSE 调试</span>
          </button>
        </div>
      </header>

      <div className="relative flex min-h-0 flex-1 bg-[#f8fafc]/60">
        <div
          ref={viewportRef}
          onScroll={onHistoryScroll}
          className={cn('min-w-0 flex-1 overflow-y-auto px-3.5 pt-4 pb-6 sm:px-5 sm:pt-6 sm:pb-8', showNavigator && 'pl-11')}
        >
          <div className="mx-auto max-w-3xl">
            {runtime.messages.length === 0 && !isStreaming && (
              <div className="animate-fade-up pt-10 pb-6">
                <div className="mb-8 flex flex-col items-center text-center">
                  <BrandLogo size="md" />
                  <h3 className="mt-4 text-xl font-bold tracking-tight text-slate-950">
                    开始一段新对话
                  </h3>
                  <p className="mt-1.5 max-w-md text-xs leading-relaxed text-slate-500">
                    在下方输入框直接提问，或点击推荐示例快速体验多职责编排与知识库检索
                  </p>
                </div>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  {ORCHESTRATOR_PROMPTS.map(({ icon: Icon, label, text }) => (
                    <button
                      key={text}
                      type="button"
                      onClick={() => { if (!isInterrupted) sendMessage(text); }}
                      className="group flex cursor-pointer flex-col justify-between rounded-xl border border-[#E2E8F0] bg-white p-4 text-left transition-all duration-150 hover:border-[#1D4ED8]/45 hover:shadow-[0_8px_24px_rgba(29,78,216,0.08)]"
                    >
                      <div>
                        <span className="mb-2.5 inline-flex items-center gap-1.5 rounded-md bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-600 transition-colors group-hover:bg-[#DBEAFE] group-hover:text-[#1D4ED8]">
                          <Icon className="h-3 w-3" />
                          {label}
                        </span>
                        <span className="block text-xs leading-relaxed text-slate-700 group-hover:text-slate-950">
                          {text}
                        </span>
                      </div>
                      <span className="mt-3.5 flex items-center justify-end text-slate-300 transition-all group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-slate-900">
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

      <div className="shrink-0 bg-gradient-to-t from-[#f8fafc] via-[#f8fafc] to-transparent px-2.5 pt-1 pb-[max(0.625rem,env(safe-area-inset-bottom))] sm:px-5 sm:pb-4">
        <NodeStatusBar activeNode={runtime.activeTasks.at(-1)?.node ?? null} status={runtime.status} />

        <div className="mx-auto max-w-3xl">
          <AnimatePresence mode="wait" initial={false}>
            {runtime.pendingInterrupt && (
              <HitlInterruptRenderer
                key={runtime.pendingInterrupt.interrupt_id}
                interrupt={runtime.pendingInterrupt}
                disabled={requestActive}
                onSubmit={(decision) => {
                  followLatestReply();
                  onResumeInterrupt(runtime.pendingInterrupt!.interrupt_id, decision);
                }}
              />
            )}
          </AnimatePresence>
          <ChatComposer
            models={models}
            modelPreferencesPending={modelPreferencesPending}
            attachedEmbeddingModels={attachedEmbeddingModels}
            embeddingConflict={embeddingConflict}
            knowledgeBases={knowledgeBases}
            attachedKbIds={attachedKbIds}
            onSelectModel={onSelectModel}
            onToggleKnowledgeBase={onToggleKnowledgeBase}
            onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace}
            onSendMessage={sendMessage}
            onStopStreaming={onStopStreaming}
            onFocusInput={followLatestReply}
            isStreaming={isStreaming}
            isInterrupted={isInterrupted}
            voiceControls={accountId !== undefined && (
              <VoiceControls
                key={accountId}
                accountId={accountId}
                threadId={threadId}
                completedReply={runtime.completedReply}
                busy={requestActive || isStreaming || isInterrupted}
                interrupted={isInterrupted}
                onTranscript={sendMessage}
              />
            )}
          />
        </div>
      </div>
    </section>
  );
}
