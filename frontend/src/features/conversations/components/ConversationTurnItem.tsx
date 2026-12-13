// 单轮对话渲染组件：使用自定义浅比较 memo 隔离历史轮次，流式输出高频更新时避免重复解析历史 Markdown。

import { memo, useCallback, useMemo } from 'react';
import { ChevronDown, ShieldAlert } from 'lucide-react';
import { openSidePanelSourceTab } from '@/features/diagnostics/controller';
import type { JsonValue, KnowledgeSource } from '@/protocol/events';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { buildTurnCitations } from '../citations';
import { ToolCallCard } from '../execution/components/ToolCallCard';
import { isAnswer, type ChatTurn } from '../turns';
import { MarkdownBlock } from './MarkdownBlock';

function formatElapsed(milliseconds: number) {
  if (milliseconds < 1000) return '不到 1 秒';
  const total = Math.floor(milliseconds / 1000);
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return minutes ? `${minutes} 分 ${seconds} 秒` : `${seconds} 秒`;
}

export interface ConversationTurnItemProps {
  turn: ChatTurn;
  live: boolean;
  isStreaming: boolean;
  isInterrupted: boolean;
  pendingInterruptQuestion?: JsonValue;
  kbNameMap: Map<string, string>;
}

function areTurnPropsEqual(prev: ConversationTurnItemProps, next: ConversationTurnItemProps): boolean {
  if (
    prev.live !== next.live
    || prev.isStreaming !== next.isStreaming
    || prev.isInterrupted !== next.isInterrupted
    || prev.pendingInterruptQuestion !== next.pendingInterruptQuestion
    || prev.kbNameMap !== next.kbNameMap
    || prev.turn.id !== next.turn.id
    || prev.turn.user !== next.turn.user
    || prev.turn.replies.length !== next.turn.replies.length
  ) {
    return false;
  }
  for (let i = 0; i < prev.turn.replies.length; i += 1) {
    if (prev.turn.replies[i] !== next.turn.replies[i]) {
      return false;
    }
  }
  return true;
}

function ConversationTurnItemBase({
  turn,
  live,
  isStreaming,
  isInterrupted,
  pendingInterruptQuestion,
  kbNameMap,
}: ConversationTurnItemProps) {
  const answers = useMemo(() => turn.replies.filter(isAnswer), [turn.replies]);
  const steps = useMemo(
    () => turn.replies.filter((reply) => reply.progress?.length || reply.tool_calls.length),
    [turn.replies],
  );
  // 正文到达前展示实时步骤，一旦正文开始显示便折叠过程。
  const showLiveSteps = live && answers.length === 0;
  const elapsed = turn.user?.duration_ms;
  const summary = live
    ? isInterrupted ? '等待你的回复' : '执行中'
    : elapsed != null ? `用时 ${formatElapsed(elapsed)}` : '执行过程';

  // 引用的唯一键来自父块 ID，正文和工具卡片据此统一在右侧侧边栏打开来源标签页。
  const sources = useMemo(() => {
    const map = new Map<string, KnowledgeSource>();
    for (const reply of turn.replies) {
      for (const call of reply.tool_calls) {
        for (const source of call.sources ?? []) map.set(source.parent_id, source);
      }
    }
    return map;
  }, [turn.replies]);

  const citations = useMemo(() => {
    const combinedAnswerText = answers.map((reply) => reply.content).join('\n');
    return buildTurnCitations(combinedAnswerText, sources, kbNameMap);
  }, [answers, sources, kbNameMap]);

  const openSourceInSidePanel = useCallback(
    (parentId: string) => {
      const item = citations.items.find((entry) => entry.source.parent_id === parentId);
      if (item) {
        openSidePanelSourceTab({
          source: item.source,
          number: item.number,
          kbName: item.kbName,
          cited: item.cited,
        });
        return;
      }
      const fallback = sources.get(parentId);
      if (fallback) {
        openSidePanelSourceTab({
          source: fallback,
          kbName: kbNameMap.get(fallback.kb_id),
        });
      }
    },
    [citations.items, kbNameMap, sources],
  );

  return (
    <div data-conversation-turn={turn.user?.id} className="space-y-4">
      {turn.user && (
        <div className="animate-fade-up flex justify-end">
          <div className="max-w-[78%] whitespace-pre-wrap rounded-2xl rounded-br-md border border-blue-200/70 bg-blue-50/85 px-4 py-2.5 text-[14.5px] leading-relaxed text-slate-900 shadow-[0_1px_2px_rgba(37,99,235,0.05)]">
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
                    waiting={
                      live
                      && call.name === 'ask_human'
                      && isInterrupted
                      && pendingInterruptQuestion === call.args.question
                    }
                    onInspectSource={(source) => openSourceInSidePanel(source.parent_id)}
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
          <BrandLogo size="xs" variant="subtle" className="mt-0.5 rounded-xl" />
          <div className="min-w-0 flex-1 pt-0.5">
            {reply.compliance_violation ? (
              <div
                role="alert"
                className="rounded-2xl border border-amber-200/90 bg-amber-50/75 px-4 py-3.5 text-slate-900 shadow-[0_1px_2px_rgba(217,119,6,0.06)]"
              >
                <div className="flex items-start gap-2.5">
                  <span className="mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg bg-amber-100 text-amber-700">
                    <ShieldAlert aria-hidden="true" className="size-4" />
                  </span>
                  <div className="min-w-0 flex-1 space-y-1.5">
                    <div className="text-[13.5px] font-semibold text-amber-950">
                      内容违反世界和平
                    </div>
                    {reply.compliance_violation.violated_rules.length > 0 ? (
                      <div className="flex flex-wrap gap-1.5">
                        {reply.compliance_violation.violated_rules.map((rule) => (
                          <span
                            key={rule}
                            className="inline-flex items-center rounded-md border border-amber-300/80 bg-white/80 px-2.5 py-1 text-[12.5px] font-medium leading-relaxed text-amber-900"
                          >
                            {rule}
                          </span>
                        ))}
                      </div>
                    ) : reply.compliance_violation.notice ? (
                      <p className="text-[13.5px] leading-relaxed text-amber-900/90">
                        {reply.compliance_violation.notice}
                      </p>
                    ) : null}
                  </div>
                </div>
              </div>
            ) : (
              <MarkdownBlock
                content={reply.content}
                sources={sources}
                sourceNumbers={citations.numberById}
                kbNameMap={kbNameMap}
                onInspectSource={openSourceInSidePanel}
              />
            )}
          </div>
        </div>
      ))}
    </div>
  );
}

export const ConversationTurnItem = memo(ConversationTurnItemBase, areTurnPropsEqual);
