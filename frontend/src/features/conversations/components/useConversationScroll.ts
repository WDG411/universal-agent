import { useLayoutEffect, useRef, useState } from 'react';
import type { ThreadChatRuntime } from '../runtime/reducer';

const TURN_SELECTOR = '[data-conversation-turn]';
const TURN_TOP_GAP = 20;
const BOTTOM_GAP = 32;

export function useConversationScroll(threadId: string | undefined, runtime: ThreadChatRuntime) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const followingLatest = useRef(true);
  const jumpPosition = useRef<number | null>(null);
  const [activeTurnId, setActiveTurnId] = useState<string>();
  const { messages, pendingInterrupt } = runtime;

  useLayoutEffect(() => {
    followingLatest.current = true;
    jumpPosition.current = null;
  }, [threadId]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport || !followingLatest.current) return;

    viewport.scrollTop = viewport.scrollHeight;
    const frame = requestAnimationFrame(() => {
      if (followingLatest.current) setActiveTurnId(undefined);
    });
    return () => cancelAnimationFrame(frame);
  }, [messages, pendingInterrupt, threadId]);

  function onHistoryScroll() {
    const viewport = viewportRef.current;
    if (!viewport) return;

    // 点击定位时，哪怕目标被滚动边界截住，也先保留用户选中的轮次。
    if (jumpPosition.current !== null && Math.abs(jumpPosition.current - viewport.scrollTop) <= 1) return;
    jumpPosition.current = null;
    followingLatest.current = viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop <= BOTTOM_GAP;
    if (followingLatest.current) {
      setActiveTurnId(undefined);
      return;
    }

    const anchors = viewport.querySelectorAll<HTMLElement>(TURN_SELECTOR);
    const readingLine = viewport.getBoundingClientRect().top + Math.min(viewport.clientHeight / 4, 96);
    let activeAnchor = anchors[0];
    for (const anchor of anchors) {
      if (anchor.getBoundingClientRect().top > readingLine) break;
      activeAnchor = anchor;
    }
    setActiveTurnId(activeAnchor?.dataset.conversationTurn);
  }

  function navigateToTurn(id: string) {
    const viewport = viewportRef.current;
    const anchor = viewport && Array.from(viewport.querySelectorAll<HTMLElement>(TURN_SELECTOR))
      .find((element) => element.dataset.conversationTurn === id);
    if (!viewport || !anchor) return;

    followingLatest.current = false;
    viewport.scrollTop += anchor.getBoundingClientRect().top - viewport.getBoundingClientRect().top - TURN_TOP_GAP;
    jumpPosition.current = viewport.scrollTop;
    setActiveTurnId(id);
  }

  function followLatestReply() {
    jumpPosition.current = null;
    followingLatest.current = true;
    setActiveTurnId(undefined);
  }

  return { viewportRef, activeTurnId, onHistoryScroll, navigateToTurn, followLatestReply };
}
