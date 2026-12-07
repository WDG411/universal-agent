// 内置多标签页右侧工作面板外壳：桌面端与聊天区共用容器且支持自由拖拽控制宽度，移动端保持侧滑抽屉覆盖。

import { useEffect, useRef, useState, useSyncExternalStore, type PointerEvent as ReactPointerEvent } from 'react';
import { Activity, FileText, X } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import type { ThreadStateResponse } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { MAX_PANEL_WIDTH, MIN_PANEL_WIDTH, SSE_TAB_ID, useInspectorStore } from '../store';
import { SourceTabView } from './SourceTabView';
import { SseInspectorView } from './SseInspectorView';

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

export function InspectorDrawer({
  threadId,
  serverState,
  isStateLoading,
  onRefreshState,
}: InspectorDrawerProps) {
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
  const turns = useInspectorStore((state) => (threadId ? state.turnsByThread[threadId] : undefined));
  const liveState = useInspectorStore((state) => (threadId ? state.liveStateByThread[threadId] : undefined));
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
    const nextWidth = Math.min(
      maxAllowed,
      Math.max(MIN_PANEL_WIDTH, Math.round(drag.startWidth + (drag.startX - event.clientX))),
    );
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
        <SseInspectorView
          threadId={threadId}
          turns={turns}
          displayState={displayState}
          isStateLoading={isStateLoading}
          onRefreshState={onRefreshState}
          onClearThreadEvents={clearThreadEvents}
        />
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
