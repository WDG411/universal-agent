// 按需查看事件、token 合并内容和服务端图快照。

import { useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import {
  Activity,
  ChevronDown,
  ChevronRight,
  Database,
  RefreshCw,
  Trash2,
  X,
} from 'lucide-react';
import { motion } from 'motion/react';
import type { ThreadStateResponse } from '@/protocol/api';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import type { RecordedSseEvent } from '../eventLog';
import { useInspectorStore } from '../store';

interface InspectorDrawerProps {
  threadId?: string;
  serverState?: ThreadStateResponse;
  isStateLoading: boolean;
  onRefreshState: () => void;
}

function eventTone(eventName: RecordedSseEvent['event']['event']) {
  if (eventName === 'error') return 'red' as const;
  if (eventName === 'interrupt') return 'amber' as const;
  if (eventName === 'tool_call' || eventName === 'tool_result') return 'blue' as const;
  if (eventName === 'done') return 'green' as const;
  return 'neutral' as const;
}

// 运行中可以展开近期的原始分片，结束后查阅合并文本。
function TokenRow({ item }: { item: RecordedSseEvent }) {
  if (item.event.event !== 'token' || !item.tokenBatch) return null;
  const { count, fragments } = item.tokenBatch;
  const { content, reasoning, message_id } = item.event.data;
  return (
    <details className="group rounded-xl border border-zinc-200/80 bg-zinc-50/50">
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-2.5 py-2">
        <span className="flex items-center gap-1.5">
          <ChevronDown className="h-3 w-3 text-zinc-400 group-open:rotate-180" />
          <Badge className="font-mono text-[10px]">token</Badge>
          <span className="text-zinc-500">{fragments ? `${count} 个分片` : `已合并 ${count} 个分片`}</span>
        </span>
        <span className="font-mono text-[10px] text-zinc-400">{item.timestamp}</span>
      </summary>
      <div className="max-h-64 overflow-auto border-t border-zinc-200/70 bg-white px-3 py-2">
        <p className="mb-2 break-all font-mono text-[10px] text-zinc-500">{message_id}</p>
        {fragments ? (
          <>
            {count > fragments.length && (
              <p className="mb-2 text-zinc-500">显示最近 {fragments.length} 个分片</p>
            )}
            <pre className="whitespace-pre-wrap break-all font-mono text-[11px]">
              {JSON.stringify(fragments, null, 2)}
            </pre>
          </>
        ) : (
          <>
            {reasoning && <pre className="mb-2 whitespace-pre-wrap break-all text-zinc-500">{reasoning}</pre>}
            {content && <pre className="whitespace-pre-wrap break-all text-zinc-900">{content}</pre>}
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

  return (
    <div className="overflow-hidden rounded-xl border border-zinc-200/80 bg-zinc-50/50">
      <button
        type="button"
        onClick={() => setExpanded((prev) => !prev)}
        className="flex w-full items-center justify-between px-2.5 py-2 text-left transition-colors hover:bg-zinc-100/80 cursor-pointer"
      >
        <div className="flex items-center gap-1.5">
          {expanded ? (
            <ChevronDown className="h-3 w-3 text-zinc-400" />
          ) : (
            <ChevronRight className="h-3 w-3 text-zinc-400" />
          )}
          <Badge tone={eventTone(item.event.event)} className="font-mono text-[10px]">
            {item.event.event}
          </Badge>
        </div>
        <span className="font-mono text-[10px] text-zinc-400">{item.timestamp}</span>
      </button>

      {expanded && (
        <pre className="overflow-x-auto border-t border-zinc-200/70 bg-white px-3 py-2 font-mono text-[11px] leading-relaxed whitespace-pre-wrap break-all text-zinc-700">
          {JSON.stringify(item.event.data, null, 2)}
        </pre>
      )}
    </div>
  );
}

export function InspectorDrawer({
  threadId,
  serverState,
  isStateLoading,
  onRefreshState,
}: InspectorDrawerProps) {
  const [tab, setTab] = useState<'events' | 'state'>('events');
  const isOpen = useInspectorStore((s) => s.isOpen);
  const toggleOpen = useInspectorStore((s) => s.toggleOpen);
  const eventsByThread = useInspectorStore((s) => s.eventsByThread);
  const liveStateByThread = useInspectorStore((s) => s.liveStateByThread);
  const clearThreadEvents = useInspectorStore((s) => s.clearThreadEvents);

  if (!isOpen) {
    return null;
  }

  const events = threadId ? (eventsByThread[threadId] ?? []) : [];
  const liveState = threadId ? liveStateByThread[threadId] : undefined;
  // 优先使用主动加载的后端快照，缺少时回退到随 SSE 更新的图状态。
  const displayState = serverState ?? liveState;

  return (
    <motion.aside
      initial={{ opacity: 0, x: 18 }}
      animate={{ opacity: 1, x: 0 }}
      transition={{ duration: 0.18 }}
      className="flex h-full w-[380px] shrink-0 flex-col border-l border-zinc-200/80 bg-white"
    >
      <div className="flex h-13 items-center justify-between border-b border-zinc-200/70 px-4">
        <div className="flex items-center gap-2">
          <span className="text-xs font-semibold tracking-tight text-zinc-900">调试检查器</span>
          {threadId && (
            <span className="rounded-md bg-zinc-100 px-1.5 py-0.5 font-mono text-[10px] text-zinc-500">
              {threadId.slice(0, 8)}
            </span>
          )}
        </div>
        <Button size="icon" variant="ghost" onClick={toggleOpen} title="收起调试面板" className="h-7 w-7">
          <X className="h-3.5 w-3.5" />
        </Button>
      </div>

      <Tabs.Root
        value={tab}
        onValueChange={(value) => setTab(value as 'events' | 'state')}
        className="flex min-h-0 flex-1 flex-col"
      >
        <div className="flex items-center justify-between border-b border-zinc-100 px-3.5 py-2">
          <Tabs.List className="flex items-center gap-0.5 rounded-xl bg-zinc-100 p-0.5 text-xs">
            <Tabs.Trigger
              value="events"
              className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-zinc-500 transition-all hover:text-zinc-800 data-[state=active]:bg-white data-[state=active]:font-medium data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer"
            >
              <Activity className="h-3.5 w-3.5" />
              <span>SSE ({events.length})</span>
            </Tabs.Trigger>
            <Tabs.Trigger
              value="state"
              className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-zinc-500 transition-all hover:text-zinc-800 data-[state=active]:bg-white data-[state=active]:font-medium data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer"
            >
              <Database className="h-3.5 w-3.5" />
              <span>Graph State</span>
            </Tabs.Trigger>
          </Tabs.List>

          {tab === 'events' && threadId && (
            <Button
              size="icon"
              variant="ghost"
              onClick={() => clearThreadEvents(threadId)}
              title="清空事件记录"
              className="h-7 w-7 text-zinc-400 hover:text-zinc-700"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </Button>
          )}

          {tab === 'state' && threadId && (
            <Button
              size="icon"
              variant="ghost"
              onClick={onRefreshState}
              disabled={isStateLoading}
              title="刷新后端快照"
              className="h-7 w-7 text-zinc-500 hover:text-zinc-900"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${isStateLoading ? 'animate-spin' : ''}`} />
            </Button>
          )}
        </div>

        <Tabs.Content value="events" className="flex-1 overflow-y-auto p-3.5 text-xs outline-none">
          {!threadId ? (
            <div className="py-10 text-center text-zinc-400">选择或新建会话后查看实时运行数据</div>
          ) : events.length === 0 ? (
            <div className="py-10 text-center text-zinc-400">暂无 SSE 事件流</div>
          ) : (
            <div className="space-y-1.5">
              {events.map((item) => item.event.event === 'token'
                ? <TokenRow key={item.id} item={item} />
                : <EventRow key={item.id} item={item} />)}
            </div>
          )}
        </Tabs.Content>

        <Tabs.Content value="state" className="flex-1 overflow-y-auto p-3.5 text-xs outline-none">
          {!threadId ? (
            <div className="py-10 text-center text-zinc-400">选择或新建会话后查看实时运行数据</div>
          ) : displayState ? (
            <div className="space-y-3">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-[11px] font-medium text-zinc-500">next_nodes</span>
                {displayState.next_nodes.length === 0 ? (
                  <Badge>END</Badge>
                ) : (
                  displayState.next_nodes.map((node) => (
                    <Badge key={node} tone="amber">
                      {node}
                    </Badge>
                  ))
                )}
              </div>
              <pre className="overflow-x-auto rounded-xl border border-zinc-200 bg-zinc-900 p-3 font-mono text-[11px] leading-relaxed text-zinc-100">
                {JSON.stringify(displayState, null, 2)}
              </pre>
            </div>
          ) : (
            <div className="py-10 text-center text-zinc-400">当前会话尚无持久化 State</div>
          )}
        </Tabs.Content>
      </Tabs.Root>
    </motion.aside>
  );
}
