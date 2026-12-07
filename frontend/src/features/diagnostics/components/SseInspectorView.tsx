// SSE 调试标签页正文：承接实时事件流（按轮次分组折叠）与服务端 LangGraph 图状态快照查看。

import { useId, useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { ChevronRight, RefreshCw, Trash2 } from 'lucide-react';
import type { ThreadStateResponse } from '@/protocol/api';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import type { DiagnosticTurn, RecordedSseEvent } from '../eventLog';

interface SseInspectorViewProps {
  threadId?: string;
  turns?: DiagnosticTurn[];
  displayState?: Pick<ThreadStateResponse, 'next_nodes' | 'values'>;
  isStateLoading: boolean;
  onRefreshState: () => void;
  onClearThreadEvents: (threadId: string) => void;
}

function eventPillClass(eventName: RecordedSseEvent['event']['event']) {
  if (eventName === 'error') return 'bg-[#FEE2E2] text-[#991B1B]';
  if (eventName === 'interrupt') return 'bg-[#DBEAFE] text-[#1D4ED8]';
  if (eventName === 'tool_call' || eventName === 'tool_result' || eventName === 'done') {
    return 'bg-[#CCFBF1] text-[#115E59]';
  }
  return 'bg-[#F1F5F9] text-[#0F172A]';
}

function TokenRow({ item }: { item: RecordedSseEvent }) {
  if (item.event.event !== 'token' || !item.tokenBatch) return null;
  const { count, fragments } = item.tokenBatch;
  const { content, reasoning, message_id } = item.event.data;
  return (
    <details className="group overflow-hidden rounded-xl border border-[#E2E8F0] bg-[#F1F5F9]/50">
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-2.5 py-2 hover:bg-[#F1F5F9]">
        <span className="flex min-w-0 items-center gap-1.5">
          <ChevronRight className="size-3.5 shrink-0 text-[#475569] transition-transform group-open:rotate-90" />
          <span className="inline-flex shrink-0 items-center rounded-full bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] font-medium text-[#0F172A]">
            token
          </span>
          <span className="truncate text-xs text-[#475569]">
            {fragments ? `${count} 个分片` : `已合并 ${count} 个分片`}
          </span>
        </span>
        <span className="shrink-0 font-mono text-[11px] text-[#475569] tabular-nums">{item.timestamp}</span>
      </summary>
      <div className="max-h-56 overflow-auto border-t border-[#E2E8F0] bg-white px-3 py-2">
        <p className="mb-1.5 break-all font-mono text-[11px] text-[#475569]">{message_id}</p>
        {fragments ? (
          <>
            {count > fragments.length && (
              <p className="mb-1.5 text-[11px] text-[#475569]">显示最近 {fragments.length} 个分片</p>
            )}
            <pre className="break-all whitespace-pre-wrap font-mono text-[11px] text-[#0F172A]">
              {JSON.stringify(fragments, null, 2)}
            </pre>
          </>
        ) : (
          <>
            {reasoning && (
              <pre className="mb-2 break-all whitespace-pre-wrap font-mono text-[11px] text-[#475569]">
                {reasoning}
              </pre>
            )}
            {content && (
              <pre className="break-all whitespace-pre-wrap font-mono text-[11px] text-[#0F172A]">
                {content}
              </pre>
            )}
          </>
        )}
      </div>
    </details>
  );
}

function EventRow({ item }: { item: RecordedSseEvent }) {
  const [expanded, setExpanded] = useState(
    item.event.event === 'interrupt' ||
      item.event.event === 'tool_call' ||
      item.event.event === 'tool_result' ||
      item.event.event === 'error',
  );
  const isInterrupt = item.event.event === 'interrupt';

  return (
    <div
      className={cn(
        'overflow-hidden rounded-xl border border-[#E2E8F0]',
        isInterrupt ? 'bg-[#DBEAFE]/40' : 'bg-[#F1F5F9]/50',
      )}
    >
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => setExpanded((prev) => !prev)}
        className={cn(
          'group flex w-full cursor-pointer items-center justify-between gap-2 px-2.5 py-2 text-left transition-colors',
          isInterrupt ? 'hover:bg-[#DBEAFE]/70' : 'hover:bg-[#F1F5F9]',
        )}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <ChevronRight
            className={cn(
              'size-3.5 shrink-0 text-[#475569] transition-transform',
              expanded && 'rotate-90',
            )}
          />
          <span
            className={cn(
              'inline-flex shrink-0 items-center rounded-full px-2 py-0.5 font-mono text-[11px] font-medium',
              eventPillClass(item.event.event),
            )}
          >
            {item.event.event}
          </span>
        </div>
        <span className="shrink-0 font-mono text-[11px] text-[#475569] tabular-nums">{item.timestamp}</span>
      </button>

      {expanded && (
        <pre className="overflow-x-auto border-t border-[#E2E8F0] bg-white px-3 py-2 font-mono text-[11px] leading-relaxed break-all whitespace-pre-wrap text-[#0F172A]">
          {JSON.stringify(item.event.data, null, 2)}
        </pre>
      )}
    </div>
  );
}

function TurnEventGroup({ turn, defaultExpanded }: { turn: DiagnosticTurn; defaultExpanded: boolean }) {
  const [userExpanded, setUserExpanded] = useState<boolean>();
  const expanded = userExpanded ?? defaultExpanded;
  const rowsId = useId();

  return (
    <section className="overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
      <h3 className={expanded ? 'sticky top-0 z-10' : undefined}>
        <button
          type="button"
          aria-expanded={expanded}
          aria-controls={rowsId}
          onClick={() => setUserExpanded(!expanded)}
          className="group flex w-full cursor-pointer items-center gap-2 bg-[#F1F5F9] px-3 py-2 text-left text-xs font-medium text-[#0F172A] transition-colors hover:bg-[#DBEAFE]/60 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[#1D4ED8]"
        >
          <ChevronRight
            aria-hidden="true"
            className="size-3.5 shrink-0 text-[#475569] transition-transform group-aria-expanded:rotate-90 motion-reduce:transition-none"
          />
          <span className="min-w-0 flex-1 truncate">{turn.title}</span>
          <span className="shrink-0 font-mono text-[11px] text-[#475569] tabular-nums">
            {turn.rows.length} 条
          </span>
        </button>
      </h3>
      <div
        id={rowsId}
        hidden={!expanded}
        className="space-y-1.5 border-t border-[#E2E8F0] p-2"
      >
        {expanded && turn.rows.map((item) => item.event.event === 'token'
          ? <TokenRow key={item.id} item={item} />
          : <EventRow key={item.id} item={item} />)}
      </div>
    </section>
  );
}

export function SseInspectorView({
  threadId,
  turns,
  displayState,
  isStateLoading,
  onRefreshState,
  onClearThreadEvents,
}: SseInspectorViewProps) {
  const [sseSubTab, setSseSubTab] = useState<'events' | 'state'>('events');

  return (
    <Tabs.Root
      value={sseSubTab}
      onValueChange={(value) => setSseSubTab(value as 'events' | 'state')}
      className="flex min-h-0 flex-1 flex-col"
    >
      <div className="flex shrink-0 items-center justify-between gap-2 px-3 py-2.5">
        <Tabs.List className="relative grid flex-1 grid-cols-2 gap-1 rounded-full bg-[#F1F5F9] p-1">
          <span
            aria-hidden="true"
            className={cn(
              'pointer-events-none absolute inset-y-1 left-1 w-[calc(50%-0.25rem)] rounded-full bg-white shadow-sm transition-transform duration-200 ease-out',
              sseSubTab === 'state' && 'translate-x-full',
            )}
          />
          <Tabs.Trigger
            value="events"
            className={cn(
              'relative z-10 flex cursor-pointer items-center justify-center rounded-full py-1.5 text-xs font-medium transition-colors duration-200',
              sseSubTab === 'events' ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#0F172A]',
            )}
          >
            事件流
          </Tabs.Trigger>
          <Tabs.Trigger
            value="state"
            className={cn(
              'relative z-10 flex cursor-pointer items-center justify-center rounded-full py-1.5 text-xs font-medium transition-colors duration-200',
              sseSubTab === 'state' ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#0F172A]',
            )}
          >
            图状态
          </Tabs.Trigger>
        </Tabs.List>

        {sseSubTab === 'events' && threadId && (
          <Button
            size="icon"
            variant="ghost"
            onClick={() => onClearThreadEvents(threadId)}
            title="清空事件记录"
            aria-label="清空事件记录"
            className="size-7 shrink-0 text-[#64748B] hover:text-[#0F172A]"
          >
            <Trash2 className="size-3.5" />
          </Button>
        )}
        {sseSubTab === 'state' && threadId && (
          <Button
            size="icon"
            variant="ghost"
            onClick={onRefreshState}
            disabled={isStateLoading}
            title="刷新后端快照"
            aria-label="刷新后端快照"
            className="size-7 shrink-0 text-[#64748B] hover:text-[#0F172A]"
          >
            <RefreshCw className={`size-3.5 ${isStateLoading ? 'animate-spin' : ''}`} />
          </Button>
        )}
      </div>

      <Tabs.Content
        value="events"
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] text-xs outline-none"
      >
        {!threadId ? (
          <div className="py-10 text-center text-[#64748B]">选择或新建会话后查看实时运行数据</div>
        ) : !turns?.length ? (
          <div className="py-10 text-center text-[#64748B]">暂无 SSE 事件流</div>
        ) : (
          <div key={threadId} className="space-y-2">
            {turns.map((turn, index) => (
              <TurnEventGroup key={turn.id} turn={turn} defaultExpanded={index === turns.length - 1} />
            ))}
          </div>
        )}
      </Tabs.Content>

      <Tabs.Content
        value="state"
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] text-xs outline-none"
      >
        {!threadId ? (
          <div className="py-10 text-center text-[#64748B]">选择或新建会话后查看实时运行数据</div>
        ) : displayState ? (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-[11px] font-medium text-[#475569]">服务端 LangGraph 快照</span>
              {displayState.next_nodes.length === 0 ? (
                <Badge>END</Badge>
              ) : (
                displayState.next_nodes.map((node) => (
                  <span
                    key={node}
                    className="rounded-full bg-[#DBEAFE] px-2 py-0.5 font-mono text-[11px] font-medium text-[#1D4ED8]"
                  >
                    {node}
                  </span>
                ))
              )}
            </div>
            <pre className="overflow-x-auto rounded-xl border border-[#E2E8F0] bg-white p-3 font-mono text-[11px] leading-relaxed break-words whitespace-pre-wrap text-[#0F172A]">
              {JSON.stringify(displayState, null, 2)}
            </pre>
          </div>
        ) : (
          <div className="py-10 text-center text-[#64748B]">当前会话尚无持久化 State</div>
        )}
      </Tabs.Content>
    </Tabs.Root>
  );
}
