// 组合会话标题、历史、人工输入卡片和输入框。运行数据由会话状态仓库提供。

import { useEffect, useRef } from 'react';
import {
  ArrowUpRight,
  PanelRight,
  Sparkles,
  SquarePen,
} from 'lucide-react';
import { AnimatePresence } from 'motion/react';
import type { ResumeDecision } from '@/protocol/events';
import { NodeStatusBar } from '@/features/conversations/execution/components/NodeStatusBar';
import { HitlInterruptRenderer } from '@/features/conversations/hitl/registry';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { EMPTY_THREAD_RUNTIME } from '../runtime/reducer';
import { useChatStore } from '../runtime/store';
import { ChatComposer, type ComposerOptions } from './ChatComposer';
import { ConversationHistory } from './ConversationHistory';

interface ChatViewProps extends ComposerOptions {
  threadId?: string;
  threadTitle?: string;
  isInspectorOpen: boolean;
  onToggleInspector: () => void;
  onCreateFirstThread: () => void;
  onResumeInterrupt: (interruptId: string, decision: ResumeDecision) => void;
}

const ORCHESTRATOR_PROMPTS = [
  '帮我算一下 128 + 256，并告诉我现在几点',
  '帮我规划一个周末两日游方案，先问问我的偏好',
  '检索架构规范库中关于 SSE 事件与 HITL 恢复的约定',
];

export function ChatView({
  threadId,
  threadTitle,
  models,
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
  const bottomRef = useRef<HTMLDivElement | null>(null);

  // 按会话读取运行记录。没有会话时复用稳定的空状态。
  const runtime = useChatStore((state) =>
    threadId ? (state.byThread[threadId] ?? EMPTY_THREAD_RUNTIME) : EMPTY_THREAD_RUNTIME,
  );

  // 人工输入卡片在请求处理中禁用，防止重复提交同一个中断。
  const requestActive = useChatStore((state) => Boolean(threadId && state.controllers[threadId]));

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [runtime.messages, runtime.pendingInterrupt]);

  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;

  const kbNameMap = new Map(knowledgeBases.map((kb) => [kb.kb_id, kb.name]));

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
              创建会话后，可以在输入框配置模型并挂载知识库。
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
              {runtime.messages.length === 0 && !isStreaming && (
                <div className="animate-fade-up pt-10 pb-6">
                  <div className="mb-6 flex flex-col items-center text-center">
                    <div className="mb-3.5 flex h-11 w-11 items-center justify-center rounded-2xl bg-zinc-900 text-white shadow-2xs">
                      <Sparkles className="h-5 w-5" />
                    </div>
                    <h3 className="text-lg font-semibold tracking-tight text-zinc-950">
                      通用助手
                    </h3>
                    <p className="mt-1 max-w-md text-xs leading-relaxed text-zinc-500">
                      按需调用工具与查询资料。
                    </p>
                  </div>

                  <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                    {ORCHESTRATOR_PROMPTS.map((prompt) => (
                      <button
                        key={prompt}
                        type="button"
                        onClick={() => { if (!isInterrupted) onSendMessage(prompt); }}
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

              <ConversationHistory key={threadId} runtime={runtime} kbNameMap={kbNameMap} />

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
              <ChatComposer
                models={models}
                attachedEmbeddingModels={attachedEmbeddingModels}
                embeddingConflict={embeddingConflict}
                knowledgeBases={knowledgeBases}
                attachedKbIds={attachedKbIds}
                onSelectModel={onSelectModel}
                onToggleKnowledgeBase={onToggleKnowledgeBase}
                onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace}
                onSendMessage={onSendMessage}
                onStopStreaming={onStopStreaming}
                isStreaming={isStreaming}
                isInterrupted={isInterrupted}
              />
            </div>
          </div>
        </>
      )}

    </section>
  );
}
