import { useCallback } from 'react';
import type { ChatResumeRequest, ChatStreamRequest, ModelSelections } from '@/protocol/api';
import type { AgentSseEvent, ResumeDecision } from '@/protocol/events';
import { ApiError } from '@/shared/api/http';
import { postSseStream } from '@/shared/api/sse';
import { useChatStore } from '../store';

export interface UseChatStreamOptions {
  threadId?: string;
  agentId: string;
  kbIds?: string[];
  models: ModelSelections;
  onSseEvent?: (threadId: string, event: AgentSseEvent) => void;
  onStreamFinished?: (threadId: string, runId?: string) => void;
}

export function useChatStream({
  threadId,
  agentId,
  kbIds = [],
  models,
  onSseEvent,
  onStreamFinished,
}: UseChatStreamOptions) {
  const pushUserMessage = useChatStore((s) => s.pushUserMessage);
  const dispatchEvent = useChatStore((s) => s.dispatchEvent);
  const setStreamError = useChatStore((s) => s.setStreamError);
  const markCancelled = useChatStore((s) => s.markCancelled);
  const setController = useChatStore((s) => s.setController);
  const abortThread = useChatStore((s) => s.abortThread);

  const runStream = useCallback(
    async <TReq,>(targetThreadId: string, path: string, body: TReq) => {
      const controller = new AbortController();
      let runId: string | undefined;
      setController(targetThreadId, controller);

      try {
        await postSseStream({
          path,
          body,
          signal: controller.signal,
          onEvent: (event) => {
            if (event.event === 'run_start') runId = event.data.run_id;
            dispatchEvent(targetThreadId, event);
            onSseEvent?.(targetThreadId, event);
          },
        });
      } catch (err) {
        if (controller.signal.aborted) {
          markCancelled(targetThreadId);
        } else if (err instanceof ApiError) {
          setStreamError(targetThreadId, err.message);
        } else {
          setStreamError(targetThreadId, '流式连接中断，请检查后端服务状态');
        }
      } finally {
        setController(targetThreadId, undefined);
        onStreamFinished?.(targetThreadId, runId);
      }
    },
    [dispatchEvent, markCancelled, onSseEvent, onStreamFinished, setController, setStreamError],
  );

  const sendMessage = useCallback(
    async (content: string) => {
      if (!threadId) return;
      const trimmed = content.trim();
      if (!trimmed) return;

      pushUserMessage(threadId, trimmed);
      const body: ChatStreamRequest = {
        thread_id: threadId,
        message: trimmed,
        agent_id: agentId,
        kb_ids: kbIds,
        models,
      };
      await runStream(threadId, '/chat/stream', body);
    },
    [agentId, kbIds, models, pushUserMessage, runStream, threadId],
  );

  const resumeInterrupt = useCallback(
    async (interruptId: string, decision: ResumeDecision) => {
      if (!threadId) return;
      const body: ChatResumeRequest = {
        thread_id: threadId,
        interrupt_id: interruptId,
        decision,
        agent_id: agentId,
        kb_ids: kbIds,
      };
      await runStream(threadId, '/chat/resume', body);
    },
    [agentId, kbIds, runStream, threadId],
  );

  const stopStreaming = useCallback(() => {
    if (!threadId) return;
    abortThread(threadId);
  }, [abortThread, threadId]);

  return {
    sendMessage,
    resumeInterrupt,
    stopStreaming,
  };
}
