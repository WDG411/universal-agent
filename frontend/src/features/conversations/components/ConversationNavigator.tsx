import { useEffect, useId, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { Bookmark } from 'lucide-react';
import { cn } from '@/shared/lib/cn';

export interface ConversationNavigatorItem {
  id: string;
  question: string;
  answer?: string;
  bookmarkable?: boolean;
}

interface ConversationNavigatorProps {
  items: ConversationNavigatorItem[];
  activeId?: string;
  onNavigate: (id: string) => void;
  threadId: string;
  accountId?: number;
}

type NavigatorRailProps = Omit<ConversationNavigatorProps, 'threadId' | 'accountId'> & {
  storageKey?: string;
};

function readBookmarks(storageKey?: string): Set<string> {
  if (!storageKey) return new Set();
  try {
    const value: unknown = JSON.parse(localStorage.getItem(storageKey) ?? '[]');
    return new Set(Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []);
  } catch {
    return new Set();
  }
}

function previewText(value = ''): string {
  return value
    .replace(/^`{3,}[^\n]*$/gm, '')
    .replace(/^\s{0,3}(?:#{1,6}|>)[ \t]+/gm, '')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/(\*\*|__|`)(.+?)\1/g, '$2')
    .replace(/\s+/g, ' ')
    .trim();
}

function NavigatorRail({ items, activeId, onNavigate, storageKey }: NavigatorRailProps) {
  const [previewId, setPreviewId] = useState<string>();
  const [bookmarks, setBookmarks] = useState(() => readBookmarks(storageKey));
  const rail = useRef<HTMLOListElement>(null);
  const ticks = useRef(new Map<string, HTMLButtonElement>());
  const bookmarkButton = useRef<HTMLButtonElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const suppressClickTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const touchScrub = useRef<{ pointerId: number; startY: number; moved: boolean; lastId?: string } | null>(null);
  const suppressNextClick = useRef(false);
  const keyboardHelpId = useId();
  const activeIndex = items.findIndex(({ id }) => id === activeId);

  useEffect(() => () => {
    clearTimeout(closeTimer.current);
    clearTimeout(suppressClickTimer.current);
  }, []);

  useEffect(() => {
    const container = rail.current;
    const tick = activeId ? ticks.current.get(activeId) : undefined;
    if (!container || !tick || container.contains(document.activeElement)) return;
    const railRect = container.getBoundingClientRect();
    const tickRect = tick.getBoundingClientRect();
    if (tickRect.top < railRect.top) container.scrollTop += tickRect.top - railRect.top;
    else if (tickRect.bottom > railRect.bottom) container.scrollTop += tickRect.bottom - railRect.bottom;
  }, [activeId, activeIndex]);

  function openPreview(id: string) {
    clearTimeout(closeTimer.current);
    setPreviewId(id);
  }

  function closePreview(id: string) {
    setPreviewId((open) => open === id ? undefined : open);
  }

  function findTickIdAtY(clientY: number): string | undefined {
    let bestId: string | undefined;
    let bestDistance = Infinity;
    for (const item of items) {
      const el = ticks.current.get(item.id);
      if (!el) continue;
      const rect = el.getBoundingClientRect();
      if (clientY >= rect.top && clientY <= rect.bottom) return item.id;
      const center = (rect.top + rect.bottom) / 2;
      const dist = Math.abs(clientY - center);
      if (dist < bestDistance) {
        bestDistance = dist;
        bestId = item.id;
      }
    }
    return bestId;
  }

  function handleRailPointerDown(event: PointerEvent<HTMLOListElement>) {
    if (event.pointerType !== 'touch') return;
    const hitId = findTickIdAtY(event.clientY);
    touchScrub.current = { pointerId: event.pointerId, startY: event.clientY, moved: false, lastId: hitId };
    event.currentTarget.setPointerCapture(event.pointerId);
    if (hitId) openPreview(hitId);
  }

  function handleRailPointerMove(event: PointerEvent<HTMLOListElement>) {
    const scrub = touchScrub.current;
    if (!scrub || scrub.pointerId !== event.pointerId) return;
    if (Math.abs(event.clientY - scrub.startY) > 6) scrub.moved = true;
    const container = rail.current;
    if (container && container.scrollHeight > container.clientHeight) {
      const rect = container.getBoundingClientRect();
      if (event.clientY < rect.top + 20) container.scrollTop -= 12;
      else if (event.clientY > rect.bottom - 20) container.scrollTop += 12;
    }
    const hitId = findTickIdAtY(event.clientY);
    if (hitId && hitId !== scrub.lastId) {
      scrub.lastId = hitId;
      openPreview(hitId);
    }
  }

  function handleRailPointerEnd(event: PointerEvent<HTMLOListElement>) {
    const scrub = touchScrub.current;
    if (!scrub || scrub.pointerId !== event.pointerId) return;
    touchScrub.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    if (scrub.moved) {
      suppressNextClick.current = true;
      if (scrub.lastId) {
        openPreview(scrub.lastId);
        onNavigate(scrub.lastId);
      }
      clearTimeout(suppressClickTimer.current);
      suppressClickTimer.current = setTimeout(() => { suppressNextClick.current = false; }, 0);
    }
  }

  function closeAfterPointerMove(id: string, element: HTMLElement) {
    if (element.contains(document.activeElement) && document.activeElement?.matches(':focus-visible')) return;
    clearTimeout(closeTimer.current);
    // Allow the pointer to cross the gap from the tick to the preview.
    closeTimer.current = setTimeout(() => closePreview(id), 140);
  }

  function toggleBookmark(id: string) {
    const next = new Set(bookmarks);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setBookmarks(next);
    if (!storageKey) return;
    try {
      localStorage.setItem(storageKey, JSON.stringify([...next]));
    } catch {
      // The current view can still use bookmarks when storage is disabled.
    }
  }

  function focusTick(index: number) {
    ticks.current.get(items[index]?.id)?.focus();
  }

  function onTickKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number, id: string) {
    const destinations: Record<string, number | undefined> = {
      ArrowUp: Math.max(0, index - 1),
      ArrowDown: Math.min(items.length - 1, index + 1),
      Home: 0,
      End: items.length - 1,
    };
    const next = destinations[event.key];
    if (typeof next === 'number') {
      event.preventDefault();
      focusTick(next);
    } else if (event.key === 'Escape' && previewId === id) {
      event.preventDefault();
      closePreview(id);
    } else if (previewId === id && bookmarkButton.current && event.key === 'ArrowRight') {
      event.preventDefault();
      bookmarkButton.current.focus();
    }
  }

  function onBookmarkKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number, id: string) {
    if (event.key === 'ArrowLeft' || (event.key === 'Tab' && event.shiftKey)) {
      event.preventDefault();
      focusTick(index);
    } else if (event.key === 'Tab' && index + 1 < items.length) {
      event.preventDefault();
      focusTick(index + 1);
    } else if (event.key === 'Tab') {
      focusTick(index);
      closePreview(id);
    }
  }

  return (
    <nav aria-label="对话导航" className="pointer-events-auto flex max-h-[min(100%,50dvh,24rem)] w-8 flex-col [@media(pointer:coarse)]:w-9">
      <span className="sr-only" id={keyboardHelpId}>使用上下方向键选择对话轮次，按 Enter 跳转，按右方向键操作可用的书签</span>
      <ol
        ref={rail}
        onPointerDown={handleRailPointerDown}
        onPointerMove={handleRailPointerMove}
        onPointerUp={handleRailPointerEnd}
        onPointerCancel={handleRailPointerEnd}
        className="min-h-0 overflow-y-auto overscroll-contain rounded-lg p-0.5 [scrollbar-width:none] [@media(pointer:coarse)]:touch-none"
      >
        {items.map((item, index) => {
          const active = activeId === item.id;
          const bookmarked = bookmarks.has(item.id) && item.bookmarkable !== false;
          const previewed = previewId === item.id;
          const question = previewText(item.question) || '未命名问题';
          const answer = previewed ? previewText(item.answer) : '';
          const distance = activeIndex < 0 ? Infinity : Math.abs(index - activeIndex);
          let width = 'w-2.5';
          if (active || previewed) width = 'w-5';
          else if (distance === 1) width = 'w-4';
          else if (distance === 2) width = 'w-3';

          return (
            <li key={item.id}>
              <Popover.Root open={previewed} onOpenChange={(open) => { if (!open) closePreview(item.id); }}>
                <Popover.Anchor asChild>
                  <button
                    type="button"
                    ref={(element) => {
                      if (element) ticks.current.set(item.id, element);
                      else ticks.current.delete(item.id);
                    }}
                    aria-label={'跳转到第 ' + (index + 1) + ' 轮，' + question.slice(0, 100) + (bookmarked ? '，已设为书签' : '')}
                    aria-describedby={keyboardHelpId}
                    aria-current={active ? 'location' : undefined}
                    aria-expanded={previewed}
                    className={cn(
                      'group relative flex h-6 w-full cursor-pointer items-center rounded-md px-1 outline-none transition-colors hover:bg-surface-container focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-primary [@media(pointer:coarse)]:h-8',
                      previewed && 'bg-surface-container',
                    )}
                    onPointerEnter={(event) => { if (event.pointerType !== 'touch') openPreview(item.id); }}
                    onPointerLeave={(event) => { if (event.pointerType !== 'touch') closeAfterPointerMove(item.id, event.currentTarget); }}
                    onFocus={() => openPreview(item.id)}
                    onBlur={(event) => {
                      if (event.relatedTarget !== bookmarkButton.current && !event.currentTarget.matches(':hover')) {
                        closeAfterPointerMove(item.id, event.currentTarget);
                      }
                    }}
                    onKeyDown={(event) => onTickKeyDown(event, index, item.id)}
                    onClick={() => {
                      if (suppressNextClick.current) return;
                      openPreview(item.id);
                      onNavigate(item.id);
                    }}
                  >
                    <span aria-hidden="true" className={cn(
                      'h-0.5 rounded-full transition-[width,background-color] motion-reduce:transition-none',
                      width,
                      active ? 'bg-primary' : previewed || bookmarked ? 'bg-primary/65' : 'bg-outline/60',
                    )} />
                    {bookmarked && <span aria-hidden="true" className="absolute right-0.5 size-1 rounded-full bg-primary" />}
                  </button>
                </Popover.Anchor>
                <Popover.Portal>
                  <Popover.Content
                    side="right"
                    align="center"
                    sideOffset={7}
                    collisionPadding={12}
                    hideWhenDetached
                    aria-label="对话轮次预览"
                    className="z-40 w-[min(21rem,calc(100vw_-_1.5rem))] max-w-[var(--radix-popover-content-available-width)] rounded-xl border border-outline-variant bg-surface-container-lowest p-3 shadow-float outline-none dark:bg-surface-container-low"
                    onOpenAutoFocus={(event) => event.preventDefault()}
                    onCloseAutoFocus={(event) => event.preventDefault()}
                    onEscapeKeyDown={() => focusTick(index)}
                    onInteractOutside={(event) => {
                      if (event.target instanceof Node && ticks.current.get(item.id)?.contains(event.target)) event.preventDefault();
                    }}
                    onPointerEnter={() => clearTimeout(closeTimer.current)}
                    onPointerLeave={(event) => closeAfterPointerMove(item.id, event.currentTarget)}
                    onFocusCapture={() => clearTimeout(closeTimer.current)}
                  >
                    <div className="flex min-w-0 items-start gap-2">
                      <p className="line-clamp-1 min-w-0 flex-1 break-words text-sm font-semibold text-on-surface">{question}</p>
                      {item.bookmarkable !== false && (
                        <button
                          ref={previewed ? bookmarkButton : undefined}
                          type="button"
                          aria-label={bookmarked ? '移除书签' : '添加书签'}
                          aria-pressed={bookmarked}
                          className={cn(
                            '-my-1 -mr-1 inline-flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md text-on-surface-variant outline-none hover:bg-surface-container hover:text-on-surface focus-visible:ring-2 focus-visible:ring-primary',
                            bookmarked && 'text-primary hover:text-primary',
                          )}
                          onKeyDown={(event) => onBookmarkKeyDown(event, index, item.id)}
                          onClick={() => toggleBookmark(item.id)}
                        >
                          <Bookmark className={cn('size-4', bookmarked && 'fill-current')} />
                        </button>
                      )}
                    </div>
                    {answer && <p className="mt-1.5 line-clamp-3 break-words text-xs leading-5 text-on-surface-variant">{answer}</p>}
                  </Popover.Content>
                </Popover.Portal>
              </Popover.Root>
            </li>
          );
        })}
      </ol>
    </nav>
  );
}

export function ConversationNavigator({ items, activeId, onNavigate, threadId, accountId }: ConversationNavigatorProps) {
  if (!items.length) return null;
  const storageKey = accountId === undefined ? undefined : 'learn-agent-conversation-bookmarks:' + accountId + ':' + threadId;
  return <NavigatorRail key={storageKey ?? threadId} items={items} activeId={activeId} onNavigate={onNavigate} storageKey={storageKey} />;
}
