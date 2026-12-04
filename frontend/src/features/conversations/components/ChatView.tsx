// 组合会话标题、历史、人工输入卡片和输入框。运行数据由会话状态仓库提供。

import { useMemo } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import {
  ArrowRight,
  ArrowUpRight,
  BookOpen,
  Boxes,
  Compass,
  Cpu,
  Database,
  PanelRight,
  Plus,
} from 'lucide-react';
import { AnimatePresence } from 'motion/react';
import type { ResumeDecision } from '@/protocol/events';
import { NodeStatusBar } from '@/features/conversations/execution/components/NodeStatusBar';
import { HitlInterruptRenderer } from '@/features/conversations/hitl/registry';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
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
  onCreateFirstThread: () => void;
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
  onCreateFirstThread,
  onSendMessage,
  onResumeInterrupt,
  onStopStreaming,
}: ChatViewProps) {
  const navigate = useNavigate();
  const location = useLocation();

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
  const showNavigator = navigatorItems.length > 1;
  const { viewportRef, activeTurnId, onHistoryScroll, navigateToTurn, followLatestReply } =
    useConversationScroll(threadId, runtime);

  function sendMessage(content: string) {
    followLatestReply();
    onSendMessage(content);
  }

  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;
  const kbNameMap = new Map(knowledgeBases.map((kb) => [kb.kb_id, kb.name]));

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col bg-white">
      <header className="flex h-14 shrink-0 items-center justify-between border-b border-slate-200/80 bg-white/90 px-5 backdrop-blur-md">
        <div className="flex min-w-0 items-center gap-2.5">
          <h2 className="truncate text-sm font-semibold tracking-tight text-slate-950">
            {threadTitle ?? '工作台首页'}
          </h2>
          {threadId && attachedKbIds.length > 0 && (
            <span className="hidden items-center gap-1 rounded-md border border-slate-200/90 bg-slate-50 px-2 py-0.5 text-[11px] font-medium text-slate-600 sm:inline-flex">
              <Database className="size-3 text-slate-400" />
              已挂载 {attachedKbIds.length} 个知识库
            </span>
          )}
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={onToggleInspector}
            title={isInspectorOpen ? '收起调试面板' : '展开调试面板'}
            className={cn(
              'inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors',
              isInspectorOpen
                ? 'border-slate-900 bg-slate-950 text-white'
                : 'border-slate-200/90 bg-white text-slate-600 hover:border-slate-300 hover:bg-slate-50 hover:text-slate-950',
            )}
          >
            <PanelRight className="size-3.5" />
            <span className="hidden sm:inline">SSE 调试</span>
          </button>
        </div>
      </header>

      {!threadId ? (
        <div
          className="flex flex-1 flex-col items-center justify-center overflow-y-auto px-6 py-12"
          style={{
            backgroundImage: 'radial-gradient(circle at 1px 1px, rgba(148,163,184,0.18) 1px, transparent 0)',
            backgroundSize: '24px 24px',
          }}
        >
          <div className="animate-fade-up w-full max-w-2xl">
            <div className="flex flex-col items-center text-center">
              <BrandLogo size="md" />
              <h1 className="mt-5 text-2xl font-bold tracking-tight text-slate-950 sm:text-[28px]">
                今天想一起完成什么？
              </h1>
              <p className="mt-2 max-w-md text-sm leading-relaxed text-slate-500">
                创建新对话即可按职责自由切换模型、挂载私有知识库，并实时查看智能体执行链路。
              </p>

              <div className="mt-7 flex flex-wrap items-center justify-center gap-2.5">
                <button
                  type="button"
                  onClick={onCreateFirstThread}
                  className="group inline-flex h-10 cursor-pointer items-center gap-2 rounded-lg bg-slate-950 px-5 text-sm font-medium text-white shadow-[0_1px_3px_rgba(15,23,42,0.16)] transition-colors hover:bg-slate-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-slate-900/30"
                >
                  <Plus className="size-4" />
                  <span>开始新对话</span>
                  <ArrowRight className="size-3.5 transition-transform duration-150 group-hover:translate-x-0.5" />
                </button>
                <button
                  type="button"
                  onClick={onOpenKnowledgeWorkspace}
                  className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-slate-200/90 bg-white px-4 text-sm font-medium text-slate-700 transition-colors hover:border-slate-300 hover:bg-slate-50 hover:text-slate-950"
                >
                  <BookOpen className="size-4 text-slate-500" />
                  <span>知识库管理</span>
                </button>
              </div>
            </div>

            {/* 三栏工作台快捷入口卡片 */}
            <div className="mt-10 grid grid-cols-1 gap-3.5 sm:grid-cols-3">
              <button
                type="button"
                onClick={onCreateFirstThread}
                className="group flex cursor-pointer flex-col justify-between rounded-xl border border-slate-200/90 bg-white p-4 text-left shadow-[0_1px_3px_rgba(15,23,42,0.03)] transition-all hover:border-slate-300 hover:shadow-[0_6px_20px_rgba(15,23,42,0.06)]"
              >
                <div>
                  <span className="grid size-8 place-items-center rounded-lg border border-slate-200/80 bg-slate-50 text-slate-700 transition-colors group-hover:border-slate-900 group-hover:bg-slate-950 group-hover:text-white">
                    <Cpu className="size-4" />
                  </span>
                  <h3 className="mt-3 text-sm font-semibold text-slate-900">多职责对话推演</h3>
                  <p className="mt-1 text-xs leading-relaxed text-slate-500">
                    意图路由、常规回复与质量复核各司其职，支持长对话检查点恢复。
                  </p>
                </div>
                <span className="mt-4 inline-flex items-center gap-1 text-xs font-medium text-slate-600 group-hover:text-slate-950">
                  立即新建
                  <ArrowUpRight className="size-3.5 text-slate-400 transition-transform group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-slate-900" />
                </span>
              </button>

              <button
                type="button"
                onClick={onOpenKnowledgeWorkspace}
                className="group flex cursor-pointer flex-col justify-between rounded-xl border border-slate-200/90 bg-white p-4 text-left shadow-[0_1px_3px_rgba(15,23,42,0.03)] transition-all hover:border-slate-300 hover:shadow-[0_6px_20px_rgba(15,23,42,0.06)]"
              >
                <div>
                  <div className="flex items-center justify-between">
                    <span className="grid size-8 place-items-center rounded-lg border border-slate-200/80 bg-slate-50 text-slate-700 transition-colors group-hover:border-slate-900 group-hover:bg-slate-950 group-hover:text-white">
                      <Database className="size-4" />
                    </span>
                    <span className="rounded-md bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] font-medium text-slate-600">
                      {knowledgeBases.length} 个库
                    </span>
                  </div>
                  <h3 className="mt-3 text-sm font-semibold text-slate-900">私有知识库检索</h3>
                  <p className="mt-1 text-xs leading-relaxed text-slate-500">
                    上传 PDF、Office 或 Markdown 文档，支持混合召回与来源核验。
                  </p>
                </div>
                <span className="mt-4 inline-flex items-center gap-1 text-xs font-medium text-slate-600 group-hover:text-slate-950">
                  打开知识库
                  <ArrowUpRight className="size-3.5 text-slate-400 transition-transform group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-slate-900" />
                </span>
              </button>

              <button
                type="button"
                onClick={() => navigate('/settings', { state: { returnTo: location.pathname } })}
                className="group flex cursor-pointer flex-col justify-between rounded-xl border border-slate-200/90 bg-white p-4 text-left shadow-[0_1px_3px_rgba(15,23,42,0.03)] transition-all hover:border-slate-300 hover:shadow-[0_6px_20px_rgba(15,23,42,0.06)]"
              >
                <div>
                  <span className="grid size-8 place-items-center rounded-lg border border-slate-200/80 bg-slate-50 text-slate-700 transition-colors group-hover:border-slate-900 group-hover:bg-slate-950 group-hover:text-white">
                    <Boxes className="size-4" />
                  </span>
                  <h3 className="mt-3 text-sm font-semibold text-slate-900">模型与解析设置</h3>
                  <p className="mt-1 text-xs leading-relaxed text-slate-500">
                    同步百炼模型目录、配置个人 MinerU Token 与语音音色偏好。
                  </p>
                </div>
                <span className="mt-4 inline-flex items-center gap-1 text-xs font-medium text-slate-600 group-hover:text-slate-950">
                  前往设置
                  <ArrowUpRight className="size-3.5 text-slate-400 transition-transform group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-slate-900" />
                </span>
              </button>
            </div>
          </div>
        </div>
      ) : (
        <>
          <div className="relative flex min-h-0 flex-1 bg-[#f8fafc]/60">
            <div
              ref={viewportRef}
              onScroll={onHistoryScroll}
              className={cn('min-w-0 flex-1 overflow-y-auto px-5 pt-6 pb-8', showNavigator && 'pl-11')}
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
                        在下方输入框直接提问，或点击推荐示例快速体验多职责编排与知识库检索。
                      </p>
                    </div>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                      {ORCHESTRATOR_PROMPTS.map(({ icon: Icon, label, text }) => (
                        <button
                          key={text}
                          type="button"
                          onClick={() => { if (!isInterrupted) sendMessage(text); }}
                          className="group flex cursor-pointer flex-col justify-between rounded-xl border border-slate-200/90 bg-white p-4 text-left shadow-[0_1px_3px_rgba(15,23,42,0.03)] transition-all duration-150 hover:border-slate-300 hover:shadow-[0_6px_18px_rgba(15,23,42,0.06)]"
                        >
                          <div>
                            <span className="mb-2.5 inline-flex items-center gap-1.5 rounded-md bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-600 transition-colors group-hover:bg-slate-900 group-hover:text-white">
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

                <ConversationHistory key={threadId} runtime={runtime} turns={turns} kbNameMap={kbNameMap} />
              </div>
            </div>
            {showNavigator && (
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

          <div className="shrink-0 bg-gradient-to-t from-[#f8fafc] via-[#f8fafc] to-transparent px-5 pt-1 pb-5">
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
                isStreaming={isStreaming}
                isInterrupted={isInterrupted}
                voiceControls={accountId !== undefined && (
                  <VoiceControls
                    key={`${accountId}:${threadId}`}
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
        </>
      )}
    </section>
  );
}
