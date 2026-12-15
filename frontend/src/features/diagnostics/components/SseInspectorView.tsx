// SSE 调试标签页正文：承接实时事件流（按轮次分组折叠）与服务端状态图运行状态查看。

import { useId, useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { ChevronRight } from 'lucide-react';
import type { ThreadStateResponse } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';
import type { DiagnosticTurn, RecordedSseEvent } from '../eventLog';
import { useInspectorStore } from '../store';

interface SseInspectorViewProps {
  threadId?: string;
  serverState?: ThreadStateResponse;
}

function eventPillClass(eventName: RecordedSseEvent['event']['event']) {
  if (eventName === 'error') return 'bg-error-container text-on-error-container';
  if (eventName === 'interrupt') return 'bg-primary/15 text-primary';
  if (eventName === 'state_update') return 'bg-warning/15 text-warning';
  if (eventName === 'tool_call' || eventName === 'tool_result' || eventName === 'done') {
    return 'bg-success/15 text-success';
  }
  return 'bg-surface-container-high text-on-surface';
}

function TokenRow({ item }: { item: RecordedSseEvent }) {
  if (item.event.event !== 'token' || !item.tokenBatch) return null;
  const { count, fragments } = item.tokenBatch;
  const { content, reasoning, message_id } = item.event.data;
  return (
    <details className="group overflow-hidden rounded-xl border border-outline-variant bg-surface-container/60">
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-2.5 py-2 hover:bg-surface-container">
        <span className="flex min-w-0 items-center gap-1.5">
          <ChevronRight className="size-3.5 shrink-0 text-on-surface-variant transition-transform group-open:rotate-90" />
          <span className="inline-flex shrink-0 items-center rounded-full bg-surface-container-high px-2 py-0.5 font-mono text-[11px] font-medium text-on-surface">
            token
          </span>
          <span className="truncate text-xs text-on-surface-variant">
            {fragments ? `${count} 个分片` : `已合并 ${count} 个分片`}
          </span>
        </span>
        <span className="shrink-0 font-mono text-[11px] text-on-surface-variant tabular-nums">{item.timestamp}</span>
      </summary>
      <div className="max-h-56 overflow-auto border-t border-outline-variant bg-surface-container-lowest px-3 py-2 dark:bg-surface-container-low">
        <p className="mb-1.5 break-all font-mono text-[11px] text-on-surface-variant">{message_id}</p>
        {fragments ? (
          <>
            {count > fragments.length && (
              <p className="mb-1.5 text-[11px] text-on-surface-variant">显示最近 {fragments.length} 个分片</p>
            )}
            <pre className="break-all whitespace-pre-wrap font-mono text-[11px] text-on-surface">
              {JSON.stringify(fragments, null, 2)}
            </pre>
          </>
        ) : (
          <>
            {reasoning && (
              <pre className="mb-2 break-all whitespace-pre-wrap font-mono text-[11px] text-on-surface-variant">
                {reasoning}
              </pre>
            )}
            {content && (
              <pre className="break-all whitespace-pre-wrap font-mono text-[11px] text-on-surface">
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
        'overflow-hidden rounded-xl border border-outline-variant',
        isInterrupt ? 'bg-primary/10' : 'bg-surface-container/60',
      )}
    >
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => setExpanded((prev) => !prev)}
        className={cn(
          'group flex w-full cursor-pointer items-center justify-between gap-2 px-2.5 py-2 text-left transition-colors',
          isInterrupt ? 'hover:bg-primary/16' : 'hover:bg-surface-container',
        )}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <ChevronRight
            className={cn(
              'size-3.5 shrink-0 text-on-surface-variant transition-transform',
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
        <span className="shrink-0 font-mono text-[11px] text-on-surface-variant tabular-nums">{item.timestamp}</span>
      </button>

      {expanded && (
        <pre className="overflow-x-auto border-t border-outline-variant bg-surface-container-lowest px-3 py-2 font-mono text-[11px] leading-relaxed break-all whitespace-pre-wrap text-on-surface dark:bg-surface-container-low">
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
    <section className="overflow-hidden rounded-xl border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low">
      <h3 className={expanded ? 'sticky top-0 z-10' : undefined}>
        <button
          type="button"
          aria-expanded={expanded}
          aria-controls={rowsId}
          onClick={() => setUserExpanded(!expanded)}
          className="group flex w-full cursor-pointer items-center gap-2 bg-surface-container px-3 py-2 text-left text-xs font-medium text-on-surface transition-colors hover:bg-primary/10 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-primary"
        >
          <ChevronRight
            aria-hidden="true"
            className="size-3.5 shrink-0 text-on-surface-variant transition-transform group-aria-expanded:rotate-90 motion-reduce:transition-none"
          />
          <span className="min-w-0 flex-1 truncate">{turn.title}</span>
          <span className="shrink-0 font-mono text-[11px] text-on-surface-variant tabular-nums">
            {turn.rows.length} 条
          </span>
        </button>
      </h3>
      <div
        id={rowsId}
        hidden={!expanded}
        className="space-y-1.5 border-t border-outline-variant p-2"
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
  serverState,
}: SseInspectorViewProps) {
  const [sseSubTab, setSseSubTab] = useState<'events' | 'state'>('events');
  const turns = useInspectorStore((state) => (threadId ? state.turnsByThread[threadId] : undefined));
  const liveState = useInspectorStore((state) => (threadId ? state.liveStateByThread[threadId] : undefined));
  const clearThreadEvents = useInspectorStore((state) => state.clearThreadEvents);
  const serverHasValues =
    serverState !== undefined && Object.keys(serverState.values ?? {}).length > 0;
  const displayState = liveState
    ? {
        thread_id: threadId ?? serverState?.thread_id ?? '',
        checkpoint_id: serverState?.checkpoint_id ?? null,
        next_nodes: liveState.next_nodes,
        values: liveState.values,
      }
    : serverHasValues
      ? serverState
      : undefined;

  return (
    <Tabs.Root
      value={sseSubTab}
      onValueChange={(value) => setSseSubTab(value as 'events' | 'state')}
      className="flex min-h-0 flex-1 flex-col"
    >
      <div className="flex shrink-0 items-center gap-2 px-3 py-2.5">
        <Tabs.List className="relative grid flex-1 grid-cols-2 gap-1 rounded-full border border-outline-variant/60 bg-surface-container p-1">
          <span
            aria-hidden="true"
            className={cn(
              'pointer-events-none absolute inset-y-1 left-1 w-[calc(50%-0.25rem)] rounded-full bg-surface-container-lowest shadow-subtle transition-transform duration-200 ease-out dark:bg-surface-container-high',
              sseSubTab === 'state' && 'translate-x-full',
            )}
          />
          <Tabs.Trigger
            value="events"
            className={cn(
              'relative z-10 flex cursor-pointer items-center justify-center rounded-full py-1.5 text-xs font-medium transition-colors duration-150',
              sseSubTab === 'events' ? 'text-primary' : 'text-on-surface-variant hover:text-on-surface',
            )}
          >
            事件流
          </Tabs.Trigger>
          <Tabs.Trigger
            value="state"
            className={cn(
              'relative z-10 flex cursor-pointer items-center justify-center rounded-full py-1.5 text-xs font-medium transition-colors duration-150',
              sseSubTab === 'state' ? 'text-primary' : 'text-on-surface-variant hover:text-on-surface',
            )}
          >
            图状态
          </Tabs.Trigger>
        </Tabs.List>
        {threadId && Boolean(turns?.length) && sseSubTab === 'events' && (
          <button
            type="button"
            onClick={() => clearThreadEvents(threadId)}
            className="shrink-0 cursor-pointer rounded-full border border-outline-variant bg-surface-container-lowest px-2.5 py-1 text-[11px] font-medium text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface dark:bg-surface-container"
          >
            清空
          </button>
        )}
      </div>

      <Tabs.Content
        value="events"
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] text-xs outline-none"
      >
        {!threadId ? (
          <div className="py-10 text-center text-on-surface-variant">选择或新建会话后查看实时运行数据</div>
        ) : !turns?.length ? (
          <div className="py-10 text-center text-on-surface-variant">暂无 SSE 事件流</div>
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
          <div className="py-10 text-center text-on-surface-variant">选择或新建会话后查看实时运行数据</div>
        ) : displayState ? (
          <pre className="overflow-x-auto rounded-xl border border-outline-variant bg-surface-container-lowest p-3 font-mono text-[11px] leading-relaxed break-words whitespace-pre-wrap text-on-surface dark:bg-surface-container">
            {JSON.stringify(displayState, null, 2)}
          </pre>
        ) : (
          <div className="py-10 text-center text-on-surface-variant">当前会话尚无持久化 State</div>
        )}
      </Tabs.Content>
    </Tabs.Root>
  );
}
