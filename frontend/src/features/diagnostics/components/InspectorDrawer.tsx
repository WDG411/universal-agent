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

const DRAWER_EASE = [0.2, 0, 0, 1] as const;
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
  isStateLoading?: boolean;
  onRefreshState?: () => void;
}

function InspectorPanelContent({
  threadId,
  serverState,
}: {
  threadId?: string;
  serverState?: ThreadStateResponse;
}) {
  const activeTabId = useInspectorStore((s) => s.activeTabId);
  const tabs = useInspectorStore((s) => s.tabs);
  const toggleOpen = useInspectorStore((s) => s.toggleOpen);
  const setActiveTab = useInspectorStore((s) => s.setActiveTab);
  const closeTab = useInspectorStore((s) => s.closeTab);
  const activeSourceTab = tabs.find((tab) => tab.id === activeTabId);

  return (
    <div className="flex h-full min-h-0 flex-1 flex-col bg-surface-container-low text-on-surface">
      <div className="flex h-12 shrink-0 items-center border-b border-outline-variant bg-surface-container px-1.5 md:h-14">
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
                ? 'bg-surface-container-lowest text-primary shadow-subtle dark:bg-surface-container-high'
                : 'text-on-surface-variant hover:bg-surface-container-lowest/60 hover:text-on-surface',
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
                    ? 'bg-surface-container-lowest text-on-surface shadow-subtle dark:bg-surface-container-high'
                    : 'text-on-surface-variant hover:bg-surface-container-lowest/60 hover:text-on-surface',
                )}
              >
                <button
                  type="button"
                  onClick={() => setActiveTab(tab.id)}
                  title={tab.title}
                  className="inline-flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left"
                >
                  <FileText aria-hidden="true" className={cn('size-3.5 shrink-0', active ? 'text-primary' : 'text-on-surface-variant')} />
                  <span className="truncate">{tab.title}</span>
                </button>
                <button
                  type="button"
                  aria-label={`关闭 ${tab.title}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    closeTab(tab.id);
                  }}
                  className="inline-flex size-5 shrink-0 cursor-pointer items-center justify-center rounded-md text-on-surface-variant/70 transition-colors hover:bg-surface-container-high hover:text-on-surface"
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
          className="ml-1 size-7 shrink-0"
        >
          <X className="size-3.5" />
        </Button>
      </div>

      {activeSourceTab ? (
        <SourceTabView key={activeSourceTab.id} payload={activeSourceTab.payload} />
      ) : (
        <SseInspectorView
          threadId={threadId}
          serverState={serverState}
        />
      )}
    </div>
  );
}

export function InspectorDrawer({
  threadId,
  serverState,
}: InspectorDrawerProps) {
  const [resizing, setResizing] = useState(false);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const dragStateRef = useRef<{ startX: number; startWidth: number } | null>(null);

  const isOpen = useInspectorStore((s) => s.isOpen);
  const panelWidth = useInspectorStore((s) => s.panelWidth);
  const toggleOpen = useInspectorStore((s) => s.toggleOpen);
  const setPanelWidth = useInspectorStore((s) => s.setPanelWidth);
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

  if (isDesktop && !isOpen) return null;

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
              transition={{ duration: 0.2, ease: DRAWER_EASE }}
              onClick={toggleOpen}
              className="fixed inset-0 bg-inverse-surface/40 backdrop-blur-[2px] dark:bg-black/60"
            />
            <motion.aside
              role="dialog"
              aria-modal="true"
              aria-label="侧边工作面板"
              initial={{ x: '100%' }}
              animate={{ x: 0 }}
              exit={{ x: '100%' }}
              transition={{ duration: 0.24, ease: DRAWER_EASE }}
              className="relative z-10 flex h-full w-[90vw] max-w-[380px] flex-col border-l border-outline-variant bg-surface-container-low shadow-float will-change-transform"
            >
              <InspectorPanelContent threadId={threadId} serverState={serverState} />
            </motion.aside>
          </div>
        )}
      </AnimatePresence>
    );
  }

  const effectiveWidth = dragWidth ?? panelWidth;

  return (
    <aside
      aria-label="侧边工作面板"
      style={{ width: effectiveWidth }}
      className={cn(
        'relative flex h-full shrink-0 border-l border-outline-variant bg-surface-container-low',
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
          resizing && 'bg-primary/15',
        )}
      >
        <div
          className={cn(
            'mx-auto h-full w-0.5 transition-colors',
            resizing ? 'bg-primary' : 'bg-transparent group-hover:bg-primary/60',
          )}
        />
      </div>
      <InspectorPanelContent threadId={threadId} serverState={serverState} />
    </aside>
  );
}
