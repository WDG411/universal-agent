import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import {
  ArrowUp,
  ArrowUpRight,
  BookOpen,
  ChevronDown,
  PanelRight,
  Sparkles,
  Square,
  SquarePen,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import type { AgentMetaItem, KnowledgeBaseItem, MessageItem } from '@/protocol/api';
import type { KnowledgeSource, ResumeDecision } from '@/protocol/events';
import { NodeStatusBar } from '@/features/execution/components/NodeStatusBar';
import { ToolCallCard } from '@/features/execution/components/ToolCallCard';
import { HitlInterruptRenderer } from '@/features/hitl/registry';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { buildTurnCitations, type OrderedCitation } from '../citations';
import { EMPTY_THREAD_RUNTIME } from '../reducer';
import { useChatStore } from '../store';
import { AgentSelector } from './AgentSelector';
import { KnowledgePicker } from './KnowledgePicker';
import { MarkdownBlock } from './MarkdownBlock';
import { SourceDetailDialog } from './SourceCitations';

interface ChatViewProps {
  threadId?: string;
  threadTitle?: string;
  agents: AgentMetaItem[];
  agentsLoading: boolean;
  agentsError: boolean;
  selectedAgentId: string;
  knowledgeBases: KnowledgeBaseItem[];
  attachedKbIds: string[];
  onSelectAgent: (agentId: string) => void;
  onRetryAgents: () => void;
  onToggleKnowledgeBase: (kbId: string) => void;
  onOpenKnowledgeWorkspace: () => void;
  isInspectorOpen: boolean;
  onToggleInspector: () => void;
  onCreateFirstThread: () => void;
  onSendMessage: (content: string) => void;
  onResumeInterrupt: (interruptId: string, decision: ResumeDecision) => void;
  onStopStreaming: () => void;
}

const ORCHESTRATOR_PROMPTS = [
  '帮我算一下 128 + 256，并告诉我现在几点',
  '帮我规划一个周末两日游方案，先问问我的偏好',
  '检索架构规范库中关于 SSE 事件与 HITL 恢复的约定',
];

const SPECIALIST_PROMPTS: Record<string, string[]> = {
  task_agent: [
    '帮我算一下 128 + 256，并告诉我现在几点',
    '我想制定一份 4 周 Agent 进阶学习计划，先向我确认方向',
    '用简洁的要点对比 FastAPI 与 Spring Boot 的异步模型',
  ],
  knowledge_agent: [
    '查询架构规范库中关于数据库双 Schema 隔离的说明',
    '检索协议文档中 HITL 挂起态冲突的状态码约定',
    '总结业务条款手册中的核心免责条款',
  ],
};

type ChatTurn = { id: string; user?: MessageItem; replies: MessageItem[] };
function formatElapsed(milliseconds: number) {
  if (milliseconds < 1000) return '不到 1 秒';
  const total = Math.floor(milliseconds / 1000);
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return minutes ? `${minutes} 分 ${seconds} 秒` : `${seconds} 秒`;
}

function groupTurns(messages: MessageItem[]): ChatTurn[] {
  const turns: ChatTurn[] = [];
  for (const msg of messages) {
    if (msg.role === 'user') {
      turns.push({ id: msg.id, user: msg, replies: [] });
    } else {
      if (turns.length === 0) turns.push({ id: msg.id, replies: [] });
      turns.at(-1)?.replies.push(msg);
    }
  }
  return turns;
}

export function ChatView({
  threadId,
  threadTitle,
  agents = [],
  agentsLoading,
  agentsError,
  selectedAgentId,
  knowledgeBases = [],
  attachedKbIds = [],
  onSelectAgent,
  onRetryAgents,
  onToggleKnowledgeBase,
  onOpenKnowledgeWorkspace,
  isInspectorOpen,
  onToggleInspector,
  onCreateFirstThread,
  onSendMessage,
  onResumeInterrupt,
  onStopStreaming,
}: ChatViewProps) {
  const [input, setInput] = useState('');
  const [inspectedSources, setInspectedSources] = useState<{
    items: OrderedCitation[];
    activeId: string;
  } | null>(null);
  const bottomRef = useRef<HTMLDivElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  const runtime = useChatStore((state) =>
    threadId ? (state.byThread[threadId] ?? EMPTY_THREAD_RUNTIME) : EMPTY_THREAD_RUNTIME,
  );

  const requestActive = useChatStore((state) => Boolean(threadId && state.controllers[threadId]));

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [runtime.messages, runtime.pendingInterrupt]);

  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;

  const turns = groupTurns(runtime.messages);

  const activeAgent = agents.find((a) => a.agent_id === selectedAgentId);
  const starterPrompts = SPECIALIST_PROMPTS[selectedAgentId] ?? ORCHESTRATOR_PROMPTS;
  const attachedKbs = knowledgeBases.filter((kb) => attachedKbIds.includes(kb.kb_id));
  const kbNameMap = new Map(knowledgeBases.map((kb) => [kb.kb_id, kb.name]));

  function handleSend(overrideText?: string) {
    const trimmed = (overrideText ?? input).trim();
    if (!trimmed || isStreaming || isInterrupted) return;
    if (!overrideText) {
      setInput('');
    }
    onSendMessage(trimmed);
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.nativeEvent.isComposing) return;
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      handleSend();
    }
  }

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col bg-[#fbfbfb]">
      <header className="flex h-13 shrink-0 items-center justify-between border-b border-zinc-200/70 bg-[#fbfbfb]/85 px-5 backdrop-blur-md">
        <div className="min-w-0">
          <h2 className="truncate text-sm font-semibold tracking-tight text-zinc-900">
            {threadTitle ?? '新工作区'}
          </h2>
        </div>

        <div className="flex items-center gap-2">
          <Button
            size="icon"
            variant={isInspectorOpen ? 'secondary' : 'ghost'}
            onClick={onToggleInspector}
            title={isInspectorOpen ? '收起调试面板' : '展开调试面板'}
            className={cn(
              'h-8 w-8 rounded-xl',
              isInspectorOpen ? 'bg-zinc-200/80 text-zinc-950' : 'text-zinc-500 hover:text-zinc-900',
            )}
          >
            <PanelRight className="h-4 w-4" />
          </Button>
        </div>
      </header>

      {!threadId ? (
        <div className="flex flex-1 flex-col items-center justify-center px-6 text-center">
          <div className="animate-fade-up flex max-w-md flex-col items-center">
            <div className="mb-5 flex h-12 w-12 items-center justify-center rounded-2xl bg-zinc-900 text-white shadow-sm">
              <Sparkles className="h-5 w-5" />
            </div>
            <h3 className="text-xl font-semibold tracking-tight text-zinc-950">
              今天想一起完成什么？
            </h3>
            <p className="mt-2 text-xs leading-relaxed text-zinc-500">
              创建会话后，可以在输入框选择智能体并挂载知识库。
            </p>
            <Button onClick={onCreateFirstThread} className="mt-6 h-10 rounded-xl px-5">
              <SquarePen className="h-4 w-4" />
              开始新会话
            </Button>
          </div>
        </div>
      ) : (
        <>
          <div className="flex-1 overflow-y-auto px-5 pt-6 pb-8">
            <div className="mx-auto max-w-3xl">
              {turns.length === 0 && !isStreaming && (
                <div className="animate-fade-up pt-10 pb-6">
                  <div className="mb-6 flex flex-col items-center text-center">
                    <div className="mb-3.5 flex h-11 w-11 items-center justify-center rounded-2xl bg-zinc-900 text-white shadow-2xs">
                      <Sparkles className="h-5 w-5" />
                    </div>
                    <h3 className="text-lg font-semibold tracking-tight text-zinc-950">
                      {activeAgent?.name ?? '通用助手'}
                    </h3>
                    <p className="mt-1 max-w-md text-xs leading-relaxed text-zinc-500">
                      {activeAgent?.description ??
                        '按需调用工具与查询资料。'}
                    </p>
                  </div>

                  <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                    {starterPrompts.map((prompt) => (
                      <button
                        key={prompt}
                        type="button"
                        onClick={() => handleSend(prompt)}
                        className="group flex flex-col justify-between rounded-2xl border border-zinc-200/90 bg-white p-3.5 text-left shadow-2xs transition-all hover:border-zinc-300 hover:shadow-sm cursor-pointer"
                      >
                        <span className="text-xs leading-relaxed text-zinc-700 group-hover:text-zinc-950">
                          {prompt}
                        </span>
                        <span className="mt-3 flex items-center justify-end text-zinc-300 transition-colors group-hover:text-zinc-700">
                          <ArrowUpRight className="h-3.5 w-3.5" />
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              <div className="space-y-7">
                {turns.map((turn, index) => {
                  const live = index === turns.length - 1 && (isStreaming || isInterrupted);
                  const answers = turn.replies.filter((reply) => reply.content.trim() && !reply.tool_calls.length && !reply.progress?.length);
                  const showLiveSteps = live && answers.length === 0;
                  const elapsed = turn.user?.duration_ms;
                  const summary = live
                    ? isInterrupted ? '等待你的回复' : '执行中'
                    : elapsed != null ? `用时 ${formatElapsed(elapsed)}` : '执行过程';
                  const steps = turn.replies.filter((reply) => reply.progress?.length || reply.tool_calls.length);
                  const sources = new Map<string, KnowledgeSource>();
                  for (const reply of turn.replies) {
                    for (const call of reply.tool_calls) {
                      for (const source of call.sources ?? []) sources.set(source.parent_id, source);
                    }
                  }
                  const combinedAnswerText = answers.map((reply) => reply.content).join('\n');
                  const citations = buildTurnCitations(combinedAnswerText, sources, kbNameMap);
                  const openSourceDetail = (parentId: string) => {
                    if (citations.items.length === 0) return;
                    setInspectedSources({ items: citations.items, activeId: parentId });
                  };

                  return (
                    <div key={turn.id} className="space-y-4">
                      {turn.user && (
                        <div className="animate-fade-up flex justify-end">
                          <div className="max-w-[78%] whitespace-pre-wrap rounded-2xl rounded-br-md bg-zinc-200/75 px-4 py-2.5 text-[14.5px] leading-relaxed text-zinc-900">
                            {turn.user.content}
                          </div>
                        </div>
                      )}
                      {steps.length > 0 && (
                        <details
                          key={showLiveSteps ? 'live' : 'collapsed'}
                          open={showLiveSteps}
                          className="group/execution ml-10"
                        >
                          <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 rounded py-1 text-sm text-zinc-500 hover:text-zinc-800">
                            <span>{summary}</span>
                            <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 group-open/execution:rotate-180" />
                          </summary>
                          <div className="mt-1 space-y-4 border-t border-zinc-200/80 py-3">
                            {steps.map((reply) => (
                              <div key={reply.id} className="space-y-2">
                                {reply.progress?.map((item) => (
                                  <p key={item.progress_id} className="whitespace-pre-wrap break-words text-sm leading-relaxed text-zinc-800">
                                    {item.text}
                                  </p>
                                ))}
                                {reply.tool_calls.map((call) => (
                                  <ToolCallCard
                                    key={call.tool_call_id}
                                    call={call}
                                    running={live && isStreaming}
                                    waiting={live && call.name === 'ask_human' &&
                                      runtime.pendingInterrupt?.payload.question === call.args.question &&
                                      runtime.pendingInterrupt !== null}
                                    onInspectSource={(source) => openSourceDetail(source.parent_id)}
                                  />
                                ))}
                              </div>
                            ))}
                          </div>
                        </details>
                      )}
                      {!steps.length && !live && elapsed != null && (
                        <p className="ml-10 text-sm text-zinc-500">{summary}</p>
                      )}
                      {answers.map((reply) => (
                        <div key={reply.id} className="animate-fade-up flex items-start gap-3.5">
                          <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-xl border border-zinc-200 bg-white text-zinc-900 shadow-2xs">
                            <Sparkles className="h-3.5 w-3.5" />
                          </div>
                          <div className="min-w-0 flex-1 pt-0.5">
                            <MarkdownBlock
                              content={reply.content}
                              sources={sources}
                              sourceNumbers={citations.numberById}
                              kbNameMap={kbNameMap}
                              onInspectSource={openSourceDetail}
                            />
                          </div>
                        </div>
                      ))}
                    </div>
                  );
                })}

                {isStreaming && !turns.at(-1)?.replies.some(
                  (reply) => reply.content.trim() || reply.progress?.length || reply.tool_calls.length,
                ) && (
                    <div className="animate-fade-up flex items-start gap-3.5">
                      <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-xl border border-zinc-200 bg-white text-zinc-900 shadow-2xs">
                        <Sparkles className="h-3.5 w-3.5 animate-pulse text-indigo-600" />
                      </div>
                      <div className="flex items-center gap-1.5 pt-2">
                        <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-zinc-400 [animation-delay:-0.2s]" />
                        <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-zinc-400 [animation-delay:-0.1s]" />
                        <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-zinc-400" />
                      </div>
                    </div>
                  )}

                {runtime.errorMessage && (
                  <div className="animate-fade-up rounded-2xl border border-red-200 bg-red-50/80 px-4 py-3 text-xs text-red-700">
                    {runtime.errorMessage}
                  </div>
                )}
              </div>

              <div ref={bottomRef} />
            </div>
          </div>

          <div className="shrink-0 bg-gradient-to-t from-[#fbfbfb] via-[#fbfbfb] to-transparent px-5 pt-1 pb-5">
            <NodeStatusBar activeNode={runtime.activeTasks.at(-1)?.node ?? null} status={runtime.status} />

            <div className="mx-auto max-w-3xl">
              <AnimatePresence mode="wait" initial={false}>
                {runtime.pendingInterrupt && (
                  <HitlInterruptRenderer
                    key={runtime.pendingInterrupt.interrupt_id}
                    interrupt={runtime.pendingInterrupt}
                    disabled={requestActive}
                    onSubmit={(decision) =>
                      onResumeInterrupt(runtime.pendingInterrupt!.interrupt_id, decision)
                    }
                  />
                )}
              </AnimatePresence>
              <motion.div
                key="composer"
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: 8 }}
                transition={{ duration: 0.16 }}
                className={cn(runtime.pendingInterrupt && 'mt-2', "rounded-2xl border border-zinc-200/90 bg-white p-2.5 shadow-[0_2px_12px_rgba(0,0,0,0.04)] transition-all focus-within:border-zinc-400 focus-within:shadow-[0_4px_20px_rgba(0,0,0,0.06)]")}
              >
                {attachedKbs.length > 0 && (
                  <div className="mb-1.5 flex flex-wrap items-center gap-1.5 px-1.5 pt-0.5">
                    {attachedKbs.map((kb) => (
                      <span
                        key={kb.kb_id}
                        className="inline-flex items-center gap-1 rounded-lg border border-emerald-200 bg-emerald-50/70 px-2 py-0.5 text-[11px] font-medium text-emerald-800"
                      >
                        <BookOpen className="h-3 w-3 text-emerald-600" />
                        <span>{kb.name}</span>
                        <button
                          type="button"
                          onClick={() => onToggleKnowledgeBase(kb.kb_id)}
                          className="ml-0.5 rounded p-0.5 text-emerald-600 hover:bg-emerald-100 cursor-pointer"
                        >
                          <X className="h-2.5 w-2.5" />
                        </button>
                      </span>
                    ))}
                  </div>
                )}

                <textarea
                  ref={textareaRef}
                  value={input}
                  onChange={(e) => setInput(e.target.value)}
                  onKeyDown={handleKeyDown}
                  rows={2}
                  disabled={isStreaming || isInterrupted}
                  placeholder={isInterrupted ? '请先回答上方的问题' : `给 ${activeAgent?.name ?? 'Agent'} 发消息…`}
                  className="max-h-40 w-full resize-none bg-transparent px-2 py-1 text-sm leading-relaxed text-zinc-900 placeholder:text-zinc-400 focus:outline-none disabled:cursor-not-allowed disabled:text-zinc-400"
                />

                <div className="mt-1.5 flex items-center justify-between px-1">
                  <div className="flex items-center gap-2">
                    <KnowledgePicker
                      knowledgeBases={knowledgeBases}
                      selectedKbIds={attachedKbIds}
                      disabled={isStreaming}
                      onToggleKb={onToggleKnowledgeBase}
                      onOpenWorkspace={onOpenKnowledgeWorkspace}
                    />
                  </div>
                  <div className="flex items-center gap-2">
                    <AgentSelector
                      agents={agents}
                      selectedAgentId={selectedAgentId}
                      isLoading={agentsLoading}
                      isError={agentsError}
                      inProgress={isStreaming || isInterrupted}
                      onChange={onSelectAgent}
                      onRetry={onRetryAgents}
                    />
                    {isStreaming ? (
                      <button
                        type="button"
                        onClick={onStopStreaming}
                        title="停止生成"
                        className="flex h-8 w-8 items-center justify-center rounded-full bg-zinc-900 text-white transition-all hover:bg-zinc-700 active:scale-95 cursor-pointer"
                      >
                        <Square className="h-3 w-3 fill-current" />
                      </button>
                    ) : (
                      <button
                        type="button"
                        onClick={() => handleSend()}
                        disabled={isInterrupted || !input.trim()}
                        title="发送"
                        className="flex h-8 w-8 items-center justify-center rounded-full bg-blue-600 text-white transition-all hover:bg-blue-700 active:scale-95 disabled:cursor-not-allowed disabled:bg-zinc-200 disabled:text-zinc-400 cursor-pointer"
                      >
                        <ArrowUp className="h-4 w-4" />
                      </button>
                    )}
                  </div>
                </div>
              </motion.div>
            </div>
          </div>
        </>
      )}

      <SourceDetailDialog
        items={inspectedSources?.items ?? []}
        activeId={inspectedSources?.activeId ?? null}
        onSelectId={(parentId) =>
          setInspectedSources((prev) => (prev ? { ...prev, activeId: parentId } : null))
        }
        onClose={() => setInspectedSources(null)}
      />
    </section>
  );
}
