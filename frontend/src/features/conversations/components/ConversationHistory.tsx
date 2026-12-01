// 将扁平消息组织成轮次，独立展示问题、执行过程、正文和来源面板。

import { useState } from 'react';
import { ChevronDown, Sparkles } from 'lucide-react';
import type { MessageItem } from '@/protocol/api';
import type { KnowledgeSource } from '@/protocol/events';
import { ToolCallCard } from '../execution/components/ToolCallCard';
import { buildTurnCitations, type OrderedCitation } from '../citations';
import type { ThreadChatRuntime } from '../runtime/reducer';
import { MarkdownBlock } from './MarkdownBlock';
import { SourceDetailDialog } from './SourceCitations';

type ChatTurn = { id: string; user?: MessageItem; replies: MessageItem[] };
function formatElapsed(milliseconds: number) {
  if (milliseconds < 1000) return '不到 1 秒';
  const total = Math.floor(milliseconds / 1000);
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return minutes ? `${minutes} 分 ${seconds} 秒` : `${seconds} 秒`;
}

// 每条用户消息开启一轮，后续助手、进度和工具记录都归属同一轮。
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

interface ConversationHistoryProps {
  runtime: ThreadChatRuntime;
  kbNameMap: Map<string, string>;
}

export function ConversationHistory({ runtime, kbNameMap }: ConversationHistoryProps) {
  const [inspectedSources, setInspectedSources] = useState<{
    items: OrderedCitation[];
    activeId: string;
  } | null>(null);
  const turns = groupTurns(runtime.messages);
  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;

  return (
    <>
      <div className="space-y-7">
        {turns.map((turn, index) => {
          const live = index === turns.length - 1 && (isStreaming || isInterrupted);
          const answers = turn.replies.filter((reply) => reply.content.trim() && !reply.tool_calls.length && !reply.progress?.length);
          // 正文到达前展示实时步骤，一旦正文开始显示便折叠过程。
          const showLiveSteps = live && answers.length === 0;
          const elapsed = turn.user?.duration_ms;
          const summary = live
            ? isInterrupted ? '等待你的回复' : '执行中'
            : elapsed != null ? `用时 ${formatElapsed(elapsed)}` : '执行过程';
          const steps = turn.replies.filter((reply) => reply.progress?.length || reply.tool_calls.length);
          // 引用的唯一键来自父块 ID，正文和工具卡片据此共用来源面板。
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
      <SourceDetailDialog
        items={inspectedSources?.items ?? []}
        activeId={inspectedSources?.activeId ?? null}
        onSelectId={(parentId) =>
          setInspectedSources((prev) => (prev ? { ...prev, activeId: parentId } : null))
        }
        onClose={() => setInspectedSources(null)}
      />
    </>
  );
}
