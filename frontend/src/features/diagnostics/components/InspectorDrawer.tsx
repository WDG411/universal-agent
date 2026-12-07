// 内置多标签页右侧工作面板：桌面端与聊天区共用容器且支持自由拖拽控制宽度，移动端保持侧滑抽屉覆盖。

import { useEffect, useId, useRef, useState, useSyncExternalStore, type PointerEvent as ReactPointerEvent } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import {
  Activity,
  ChevronRight,
  FileText,
  RefreshCw,
  Trash2,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import type { ThreadStateResponse } from '@/protocol/api';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import type { DiagnosticTurn, RecordedSseEvent } from '../eventLog';
import { MAX_PANEL_WIDTH, MIN_PANEL_WIDTH, SSE_TAB_ID, useInspectorStore } from '../store';
import { SourceTabView } from './SourceTabView';

const DRAWER_EASE = [0.22, 1, 0.36, 1] as const;
const DESKTOP_MEDIA_QUERY = '(min-width: 768px)';

function subscribeDesktopMedia(onStoreChange: () => void) {
  if (typeof window === 'undefined' || !window.matchMedia) return () => {};
  const mql = window.matchMedia(DESKTOP_MEDIA_QUERY);
  mql.addEventListener('change', onStoreChange);
  return () => mql.removeEventListener('change', onStoreChange);
}

function getDesktopMediaSnapshot() {
  if (typeof window === 'undefined' || !window.matchMedia) return true;
  return window.matchMedia(DESKTOP_MEDIA_QUERY).matches;
}

interface InspectorDrawerProps {
  threadId?: string;
  serverState?: ThreadStateResponse;
  isStateLoading: boolean;
  onRefreshState: () => void;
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

export function InspectorDrawer({
  threadId,
  serverState,
  isStateLoading,
  onRefreshState,
}: InspectorDrawerProps) {
  const [sseSubTab, setSseSubTab] = useState<'events' | 'state'>('events');
  const [resizing, setResizing] = useState(false);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const dragStateRef = useRef<{ startX: number; startWidth: number } | null>(null);

  const isOpen = useInspectorStore((s) => s.isOpen);
  const panelWidth = useInspectorStore((s) => s.panelWidth);
  const activeTabId = useInspectorStore((s) => s.activeTabId);
  const tabs = useInspectorStore((s) => s.tabs);
  const toggleOpen = useInspectorStore((s) => s.toggleOpen);
  const setPanelWidth = useInspectorStore((s) => s.setPanelWidth);
  const setActiveTab = useInspectorStore((s) => s.setActiveTab);
  const closeTab = useInspectorStore((s) => s.closeTab);
  const turns = useInspectorStore((state) => threadId ? state.turnsByThread[threadId] : undefined);
  const liveState = useInspectorStore((state) => threadId ? state.liveStateByThread[threadId] : undefined);
  const clearThreadEvents = useInspectorStore((s) => s.clearThreadEvents);
  const isDesktop = useSyncExternalStore(subscribeDesktopMedia, getDesktopMediaSnapshot, () => true);

  useEffect(() => {
    if (!isOpen || isDesktop) return;
    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        toggleOpen();
      }
    }
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen, isDesktop, toggleOpen]);

  function handleResizePointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (!isDesktop) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    dragStateRef.current = { startX: event.clientX, startWidth: panelWidth };
    setResizing(true);
    setDragWidth(panelWidth);
  }

  function handleResizePointerMove(event: ReactPointerEvent<HTMLDivElement>) {
    const drag = dragStateRef.current;
    if (!drag) return;
    const maxAllowed = Math.min(MAX_PANEL_WIDTH, Math.round(window.innerWidth * 0.62));
    const nextWidth = Math.min(maxAllowed, Math.max(MIN_PANEL_WIDTH, Math.round(drag.startWidth + (drag.startX - event.clientX))));
    setDragWidth(nextWidth);
  }

  function handleResizePointerUp(event: ReactPointerEvent<HTMLDivElement>) {
    if (!dragStateRef.current) return;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    const finalWidth = dragWidth ?? panelWidth;
    dragStateRef.current = null;
    setResizing(false);
    setDragWidth(null);
    setPanelWidth(finalWidth);
  }

  const effectiveWidth = dragWidth ?? panelWidth;
  const displayState = serverState ?? liveState;
  const activeSourceTab = tabs.find((tab) => tab.id === activeTabId);

  const panelContent = (
    <div className="flex h-full min-h-0 flex-1 flex-col bg-[#F8FAFC]">
      {/* 类内置浏览器顶部标签栏：首位固定 SSE 调试（不可关闭），后续为可关闭动态标签页 */}
      <div className="flex h-11 shrink-0 items-center border-b border-[#E2E8F0] bg-[#F1F5F9]/80 px-1.5 md:h-12">
        <div
          role="tablist"
          aria-label="侧边栏标签页"
          className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          <button
            type="button"
            role="tab"
            aria-selected={activeTabId === SSE_TAB_ID}
            onClick={() => setActiveTab(SSE_TAB_ID)}
            className={cn(
              'inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium transition-colors',
              activeTabId === SSE_TAB_ID
                ? 'bg-white text-[#1D4ED8] shadow-[0_1px_2px_rgba(15,23,42,0.06)]'
                : 'text-[#475569] hover:bg-white/60 hover:text-[#0F172A]',
            )}
          >
            <Activity aria-hidden="true" className="size-3.5 shrink-0" />
            <span>SSE 调试</span>
          </button>

          {tabs.map((tab) => {
            const active = activeTabId === tab.id;
            return (
              <div
                key={tab.id}
                role="tab"
                aria-selected={active}
                className={cn(
                  'group inline-flex h-8 max-w-44 shrink-0 items-center gap-1 rounded-lg pl-2.5 pr-1 text-xs font-medium transition-colors',
                  active
                    ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgba(15,23,42,0.06)]'
                    : 'text-[#475569] hover:bg-white/60 hover:text-[#0F172A]',
                )}
              >
                <button
                  type="button"
                  onClick={() => setActiveTab(tab.id)}
                  title={tab.title}
                  className="inline-flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left"
                >
                  <FileText aria-hidden="true" className={cn('size-3.5 shrink-0', active ? 'text-[#1D4ED8]' : 'text-[#64748B]')} />
                  <span className="truncate">{tab.title}</span>
                </button>
                <button
                  type="button"
                  aria-label={`关闭 ${tab.title}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    closeTab(tab.id);
                  }}
                  className="inline-flex size-5 shrink-0 cursor-pointer items-center justify-center rounded-md text-[#94A3B8] transition-colors hover:bg-[#E2E8F0] hover:text-[#0F172A]"
                >
                  <X className="size-3" />
                </button>
              </div>
            );
          })}
        </div>

        <Button
          size="icon"
          variant="ghost"
          onClick={toggleOpen}
          title="收起侧边栏"
          aria-label="收起侧边栏"
          className="ml-1 size-7 shrink-0 text-[#64748B] hover:text-[#0F172A]"
        >
          <X className="size-3.5" />
        </Button>
      </div>

      {/* 标签页正文 */}
      {activeSourceTab ? (
        <SourceTabView key={activeSourceTab.id} payload={activeSourceTab.payload} />
      ) : (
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
                onClick={() => clearThreadEvents(threadId)}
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
      )}
    </div>
  );

  // 移动端保持右侧滑出抽屉，不共用聊天容器。
  if (!isDesktop) {
    return (
      <AnimatePresence>
        {isOpen && (
          <div className="fixed inset-0 z-50 flex justify-end">
            <motion.div
              aria-hidden="true"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.22, ease: DRAWER_EASE }}
              onClick={toggleOpen}
              className="fixed inset-0 bg-slate-950/35 backdrop-blur-[2px]"
            />
            <motion.aside
              role="dialog"
              aria-modal="true"
              aria-label="侧边工作面板"
              initial={{ x: '100%' }}
              animate={{ x: 0 }}
              exit={{ x: '100%' }}
              transition={{ duration: 0.28, ease: DRAWER_EASE }}
              className="relative z-10 flex h-full w-[90vw] max-w-[380px] flex-col border-l border-[#E2E8F0] bg-[#F8FAFC] shadow-2xl will-change-transform"
            >
              {panelContent}
            </motion.aside>
          </div>
        )}
      </AnimatePresence>
    );
  }

  // 桌面端与聊天区共用容器，支持左侧手柄自由拖拽调节宽度。
  if (!isOpen) return null;

  return (
    <aside
      aria-label="侧边工作面板"
      style={{ width: effectiveWidth }}
      className={cn(
        'relative flex h-full shrink-0 border-l border-[#E2E8F0] bg-[#F8FAFC]',
        !resizing && 'transition-[width] duration-150 ease-out',
      )}
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="拖拽调节侧边栏宽度"
        onPointerDown={handleResizePointerDown}
        onPointerMove={handleResizePointerMove}
        onPointerUp={handleResizePointerUp}
        onPointerCancel={handleResizePointerUp}
        className={cn(
          'group absolute inset-y-0 -left-1 z-20 w-2 cursor-col-resize touch-none select-none',
          resizing && 'bg-[#1D4ED8]/15',
        )}
      >
        <div
          className={cn(
            'mx-auto h-full w-0.5 transition-colors',
            resizing ? 'bg-[#1D4ED8]' : 'bg-transparent group-hover:bg-[#1D4ED8]/60',
          )}
        />
      </div>
      {panelContent}
    </aside>
  );
}
