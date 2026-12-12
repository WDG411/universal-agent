// 通用指数退避重连 GET SSE Hook：
// 供对话异步合规事件流（/chat/events）与知识库入库事件流（/knowledge/events）复用。

import { useEffect, useRef } from 'react';
import { ApiError } from '@/shared/api/http';
import { resumeSseStream, type SseFrame } from '@/shared/api/sse';
import { SessionChangedError } from '@/shared/api/token';

export interface ReconnectingSseFrameContext {
  signal: AbortSignal;
  resetBackoff: () => void;
}

export interface UseReconnectingSseOptions {
  path: string;
  enabled?: boolean;
  initialRetryMs?: number;
  maxRetryMs?: number;
  onFrame: (frame: SseFrame, context: ReconnectingSseFrameContext) => void;
}

const DEFAULT_INITIAL_RETRY_MS = 1000;
const DEFAULT_MAX_RETRY_MS = 30_000;

function isNonRetryableClientError(error: unknown): boolean {
  return (
    error instanceof ApiError &&
    error.status >= 400 &&
    error.status < 500 &&
    error.status !== 408 &&
    error.status !== 429
  );
}

export function useReconnectingSse({
  path,
  enabled = true,
  initialRetryMs = DEFAULT_INITIAL_RETRY_MS,
  maxRetryMs = DEFAULT_MAX_RETRY_MS,
  onFrame,
}: UseReconnectingSseOptions): void {
  const onFrameRef = useRef(onFrame);

  useEffect(() => {
    onFrameRef.current = onFrame;
  }, [onFrame]);

  useEffect(() => {
    if (!enabled) return undefined;

    const controller = new AbortController();
    const { signal } = controller;
    let retryMs = initialRetryMs;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const resetBackoff = () => {
      retryMs = initialRetryMs;
    };

    async function connect() {
      try {
        await resumeSseStream({
          path,
          signal,
          onFrame: (frame) => {
            onFrameRef.current(frame, { signal, resetBackoff });
          },
        });
      } catch (error) {
        if (error instanceof SessionChangedError || isNonRetryableClientError(error)) {
          return;
        }
      }
      if (signal.aborted) return;
      timer = setTimeout(() => {
        void connect();
      }, retryMs);
      retryMs = Math.min(retryMs * 2, maxRetryMs);
    }

    void connect();
    return () => {
      controller.abort();
      if (timer !== undefined) {
        clearTimeout(timer);
      }
    };
  }, [enabled, initialRetryMs, maxRetryMs, path]);
}
