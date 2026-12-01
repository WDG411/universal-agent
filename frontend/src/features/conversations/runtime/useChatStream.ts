// 调度发送、HITL 恢复和停止。通过当前请求控制器隔离迟到的回调。

import { useCallback } from 'react';
import type { ChatResumeRequest, ChatStreamRequest, ModelSelections } from '@/protocol/api';
import type { AgentSseEvent, ResumeDecision } from '@/protocol/events';
import { ApiError } from '@/shared/api/http';
import { postSseStream } from '@/shared/api/sse';
import { useChatStore } from './store';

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
      // 控制器实例是本次连接的写入资格。退出或替换请求后，忽略旧连接回调。
      const isCurrent = () => useChatStore.getState().controllers[targetThreadId] === controller;

      try {
        await postSseStream({
          path,
          body,
          signal: controller.signal,
          onEvent: (event) => {
            if (!isCurrent()) return;
            // 第一帧携带服务端 run_id；收尾时可据此定位本次运行的诊断记录。
            if (event.event === 'run_start') runId = event.data.run_id;
            // 同一事件驱动会话状态与可选的诊断回调，各自维护对应的展示数据。
            dispatchEvent(targetThreadId, event);
            onSseEvent?.(targetThreadId, event);
          },
        });
      } catch (err) {
        if (!isCurrent()) return;
        // 区分用户主动停止、API 已返回的错误和连接中断，分别更新对应状态。
        if (controller.signal.aborted) {
          markCancelled(targetThreadId);
        } else if (err instanceof ApiError) {
          setStreamError(targetThreadId, err.message);
        } else {
          setStreamError(targetThreadId, '流式连接中断，请检查后端服务状态');
        }
      } finally {
        // 仅当前连接可以清除自身的控制器并发布结束回调，避免旧连接覆盖新连接状态。
        if (isCurrent()) {
          setController(targetThreadId, undefined);
          onStreamFinished?.(targetThreadId, runId);
        }
      }
    },
    [dispatchEvent, markCancelled, onSseEvent, onStreamFinished, setController, setStreamError],
  );

  // 提交前捕获当前挂载和模型覆盖，并插入乐观用户消息。
  const sendMessage = useCallback(
    async (content: string) => {
      if (!threadId || useChatStore.getState().controllers[threadId]) return;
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

  // 提交中断 ID 和人工决定，实际执行环境由后端按原轮次恢复。
  const resumeInterrupt = useCallback(
    async (interruptId: string, decision: ResumeDecision) => {
      if (!threadId || useChatStore.getState().controllers[threadId]) return;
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

  // 停止主动取消请求，由连接的统一收尾更新状态。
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
