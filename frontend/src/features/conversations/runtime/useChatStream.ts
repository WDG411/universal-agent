// 调度发送、HITL 恢复和停止。支持基于 Last-Event-ID 的弱网 SSE 自动断线续传，并隔离旧连接回调。

import { useCallback, useRef } from 'react';
import { toast } from 'sonner';
import type { ChatResumeRequest, ChatStreamRequest, ModelSelections } from '@/protocol/api';
import { decodeAgentSseEvent, type AgentSseEvent, type ResumeDecision } from '@/protocol/events';
import { ApiError } from '@/shared/api/http';
import { postSseStream, resumeSseStream, type SseFrame } from '@/shared/api/sse';
import { SessionChangedError } from '@/shared/api/token';
import { useChatStore } from './store';
import { hasActiveStreamController, isCurrentStreamController } from './streamRegistry';

const MAX_RECONNECT_ATTEMPTS = 3;
const RECONNECT_BACKOFF_MS = [800, 1600, 2400] as const;

export type ChatStreamContext =
  | { kind: 'message'; prompt: string }
  | { kind: 'resume'; interruptId: string; prompt?: string };

export interface UseChatStreamOptions {
  threadId?: string;
  kbIds?: string[];
  models: ModelSelections;
  ensureThread?: () => Promise<string>;
  onSseEvent?: (threadId: string, event: AgentSseEvent, context: ChatStreamContext) => void;
  onStreamFinished?: (threadId: string, runId?: string) => void;
}

function sleepWithAbort(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException('Aborted', 'AbortError'));
      return;
    }
    const timer = window.setTimeout(() => {
      signal.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      window.clearTimeout(timer);
      reject(new DOMException('Aborted', 'AbortError'));
    };
    signal.addEventListener('abort', onAbort, { once: true });
  });
}

export function useChatStream({
  threadId,
  kbIds = [],
  models,
  ensureThread,
  onSseEvent,
  onStreamFinished,
}: UseChatStreamOptions) {
  const creatingRef = useRef(false);
  const pushUserMessage = useChatStore((s) => s.pushUserMessage);
  const dispatchEvent = useChatStore((s) => s.dispatchEvent);
  const setStreamError = useChatStore((s) => s.setStreamError);
  const markCancelled = useChatStore((s) => s.markCancelled);
  const setController = useChatStore((s) => s.setController);
  const abortThread = useChatStore((s) => s.abortThread);

  const runStream = useCallback(
    async <TReq,>(targetThreadId: string, path: string, body: TReq, context: ChatStreamContext) => {
      const controller = new AbortController();
      let runId: string | undefined;
      let lastEventId: string | undefined;
      let receivedDone = false;
      setController(targetThreadId, controller);
      // 仅当前控制器拥有写入资格；切换账号、重发或停止后，旧连接的迟到回调全部忽略。
      const isCurrent = () => isCurrentStreamController(targetThreadId, controller);

      const handleFrame = ({ id, event: rawEvent, data: rawData }: SseFrame) => {
        if (!isCurrent()) return;
        if (id) lastEventId = id;
        const decoded = decodeAgentSseEvent(rawEvent, rawData);
        if (!decoded) return;
        if (decoded.event === 'run_start') runId = decoded.data.run_id;
        if (decoded.event === 'done') receivedDone = true;
        dispatchEvent(targetThreadId, decoded);
        onSseEvent?.(targetThreadId, decoded, context);
      };

      const attemptReconnect = async (): Promise<boolean> => {
        if (!runId || !lastEventId || controller.signal.aborted || !isCurrent()) {
          return false;
        }
        for (let attempt = 0; attempt < MAX_RECONNECT_ATTEMPTS; attempt += 1) {
          if (receivedDone || controller.signal.aborted || !isCurrent()) {
            return receivedDone;
          }
          try {
            await sleepWithAbort(RECONNECT_BACKOFF_MS[attempt] ?? 2000, controller.signal);
            await resumeSseStream({
              path: `/chat/runs/${encodeURIComponent(runId)}/events`,
              lastEventId,
              signal: controller.signal,
              onFrame: handleFrame,
            });
            if (receivedDone) return true;
          } catch (err) {
            if (controller.signal.aborted || !isCurrent() || err instanceof SessionChangedError) {
              throw err;
            }
            if (err instanceof ApiError && err.status >= 400 && err.status < 500) {
              return false;
            }
          }
        }
        return receivedDone;
      };

      try {
        try {
          await postSseStream({
            path,
            body,
            signal: controller.signal,
            onFrame: handleFrame,
          });
        } catch (err) {
          if (!isCurrent() || err instanceof SessionChangedError || controller.signal.aborted) {
            throw err;
          }
          // 仅在网络层断开且已拿到 runId + lastEventId 时尝试自动续传；业务 4xx 错误直接透出。
          if (err instanceof ApiError && err.status >= 400 && err.status < 500) {
            throw err;
          }
          const recovered = await attemptReconnect();
          if (!recovered) throw err;
        }

        // 流正常 EOF 但未收到 done 终态帧时，先尝试基于 Redis Stream 续传补拉剩余分片。
        if (isCurrent() && !receivedDone && !controller.signal.aborted) {
          await attemptReconnect();
        }

        if (isCurrent() && !receivedDone) {
          if (controller.signal.aborted) {
            markCancelled(targetThreadId);
          } else {
            setStreamError(targetThreadId, '流式响应提前结束，正在同步最新会话历史');
          }
        }
      } catch (err) {
        if (!isCurrent() || err instanceof SessionChangedError) return;
        if (controller.signal.aborted) {
          markCancelled(targetThreadId);
        } else if (err instanceof ApiError) {
          setStreamError(targetThreadId, err.message);
        } else {
          setStreamError(targetThreadId, '流式连接中断，请检查后端服务状态');
        }
      } finally {
        if (isCurrent()) {
          setController(targetThreadId, undefined);
          onStreamFinished?.(targetThreadId, runId);
        }
      }
    },
    [dispatchEvent, markCancelled, onSseEvent, onStreamFinished, setController, setStreamError],
  );

  const sendMessage = useCallback(
    async (content: string, options?: { voiceMode?: boolean }) => {
      const trimmed = content.trim();
      if (!trimmed) return;

      let targetThreadId = threadId;
      if (!targetThreadId) {
        if (!ensureThread || creatingRef.current) return;
        creatingRef.current = true;
        try {
          targetThreadId = await ensureThread();
        } catch (err) {
          toast.error(err instanceof ApiError ? err.message : '创建会话失败');
          return;
        } finally {
          creatingRef.current = false;
        }
      }
      if (!targetThreadId || hasActiveStreamController(targetThreadId)) return;

      pushUserMessage(targetThreadId, trimmed);
      const body: ChatStreamRequest = {
        thread_id: targetThreadId,
        message: trimmed,
        kb_ids: kbIds,
        models,
        ...(options?.voiceMode ? { voice_mode: true } : {}),
      };
      await runStream(targetThreadId, '/chat/stream', body, { kind: 'message', prompt: trimmed });
    },
    [ensureThread, kbIds, models, pushUserMessage, runStream, threadId],
  );

  const resumeInterrupt = useCallback(
    async (interruptId: string, decision: ResumeDecision) => {
      if (!threadId) return;
      if (hasActiveStreamController(threadId)) return;
      const { byThread } = useChatStore.getState();
      const runtime = byThread[threadId];
      const prompt = runtime?.pendingInterrupt?.interrupt_id === interruptId
        ? runtime.messages.findLast((message) => message.role === 'user')?.content
        : undefined;
      const body: ChatResumeRequest = {
        thread_id: threadId,
        interrupt_id: interruptId,
        decision,
      };
      await runStream(threadId, '/chat/resume', body, { kind: 'resume', interruptId, prompt });
    },
    [runStream, threadId],
  );

  const stopStreaming = useCallback(() => {
    if (!threadId) return;
    abortThread(threadId);
  }, [abortThread, threadId]);

  return { sendMessage, resumeInterrupt, stopStreaming };
}
