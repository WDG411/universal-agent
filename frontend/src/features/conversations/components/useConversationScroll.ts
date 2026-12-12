import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type { ThreadChatRuntime } from '../runtime/reducer';

const TURN_SELECTOR = '[data-conversation-turn]';
const TURN_TOP_GAP = 20;
const BOTTOM_GAP = 32;

export function useConversationScroll(
  threadId: string | undefined,
  runtime: Pick<ThreadChatRuntime, 'messages' | 'pendingInterrupt'>,
) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const followingLatest = useRef(true);
  const jumpPosition = useRef<number | null>(null);
  const followRafRef = useRef<number | null>(null);
  const [activeTurnId, setActiveTurnId] = useState<string>();
  const { messages, pendingInterrupt } = runtime;

  const cancelFollowFrame = useCallback(() => {
    if (followRafRef.current !== null) {
      cancelAnimationFrame(followRafRef.current);
      followRafRef.current = null;
    }
  }, []);

  useLayoutEffect(() => {
    followingLatest.current = true;
    jumpPosition.current = null;
    cancelFollowFrame();
    return cancelFollowFrame;
  }, [cancelFollowFrame, threadId]);

  useLayoutEffect(() => {
    if (!followingLatest.current || followRafRef.current !== null) return;

    followRafRef.current = requestAnimationFrame(() => {
      followRafRef.current = null;
      const viewport = viewportRef.current;
      if (!viewport || !followingLatest.current) return;
      viewport.scrollTop = viewport.scrollHeight;
      setActiveTurnId(undefined);
    });
  }, [messages, pendingInterrupt, threadId]);

  // 监听对话滚动容器高度变化（软键盘弹起、多行输入增高、HITL 卡片展开等）：
  // 容器每帧缩小时同步补偿 scrollTop，使回复正文与底部输入框作为一个整体同步上移，不被键盘或输入框遮挡。
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport || typeof ResizeObserver === 'undefined') return;

    let prevHeight = viewport.clientHeight;
    const observer = new ResizeObserver(() => {
      const nextHeight = viewport.clientHeight;
      const delta = prevHeight - nextHeight;
      prevHeight = nextHeight;
      if (delta <= 0) return;

      if (followingLatest.current) {
        viewport.scrollTop = Math.max(0, viewport.scrollHeight - nextHeight);
      } else {
        viewport.scrollTop += delta;
      }
    });

    observer.observe(viewport);
    return () => observer.disconnect();
  }, [threadId]);

  const onHistoryScroll = useCallback(() => {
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
  }, []);

  const navigateToTurn = useCallback((id: string) => {
    const viewport = viewportRef.current;
    const anchor = viewport && Array.from(viewport.querySelectorAll<HTMLElement>(TURN_SELECTOR))
      .find((element) => element.dataset.conversationTurn === id);
    if (!viewport || !anchor) return;

    cancelFollowFrame();
    followingLatest.current = false;
    viewport.scrollTop += anchor.getBoundingClientRect().top - viewport.getBoundingClientRect().top - TURN_TOP_GAP;
    jumpPosition.current = viewport.scrollTop;
    setActiveTurnId(id);
  }, [cancelFollowFrame]);

  const followLatestReply = useCallback(() => {
    jumpPosition.current = null;
    followingLatest.current = true;
    setActiveTurnId(undefined);
    if (followRafRef.current !== null) return;
    followRafRef.current = requestAnimationFrame(() => {
      followRafRef.current = null;
      const viewport = viewportRef.current;
      if (viewport && followingLatest.current) {
        viewport.scrollTop = Math.max(0, viewport.scrollHeight - viewport.clientHeight);
      }
    });
  }, []);

  return { viewportRef, activeTurnId, onHistoryScroll, navigateToTurn, followLatestReply };
}
