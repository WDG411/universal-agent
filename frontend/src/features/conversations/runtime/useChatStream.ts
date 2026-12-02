// 调度发送、HITL 恢复和停止。通过当前请求控制器隔离迟到的回调。

import { useCallback } from 'react';  // 使用 React 的状态和生命周期能力。
import type { ChatResumeRequest, ChatStreamRequest, ModelSelections } from '@/protocol/api';  // 复用前后端互通的数据契约。
import type { AgentSseEvent, ResumeDecision } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { ApiError } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { postSseStream } from '@/shared/api/sse';  // 引入 @/shared/api/sse 提供的能力。
import { useChatStore } from './store';  // 引入 ./store 提供的能力。

export type ChatStreamContext =
  | { kind: 'message'; prompt: string }
  | { kind: 'resume'; interruptId: string; prompt?: string };

export interface UseChatStreamOptions {  // 定义 UseChatStreamOptions 所使用的字段或可选类型。
  threadId?: string;  // 提供 threadId 的值或类型约束。
  kbIds?: string[];  // 提供 kbIds 的值或类型约束。
  models: ModelSelections;  // 提供 models 的值或类型约束。
  onSseEvent?: (threadId: string, event: AgentSseEvent, context: ChatStreamContext) => void;
  onStreamFinished?: (threadId: string, runId?: string) => void;  // 将 onStreamFinished 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useChatStream({  // 声明 useChatStream 的调用入口及其输入约定。
  threadId,  // 补全当前数据结构或表达式的这一项。
  kbIds = [],  // 提供 kbIds 的值或类型约束。
  models,  // 补全当前数据结构或表达式的这一项。
  onSseEvent,  // 补全当前数据结构或表达式的这一项。
  onStreamFinished,  // 补全当前数据结构或表达式的这一项。
}: UseChatStreamOptions) {  // 补全当前数据结构或表达式的这一项。
  const pushUserMessage = useChatStore((s) => s.pushUserMessage);  // 从 Hook 取得并跟踪 pushUserMessage。
  const dispatchEvent = useChatStore((s) => s.dispatchEvent);  // 从 Hook 取得并跟踪 dispatchEvent。
  const setStreamError = useChatStore((s) => s.setStreamError);  // 从 Hook 取得并跟踪 setStreamError。
  const markCancelled = useChatStore((s) => s.markCancelled);  // 从 Hook 取得并跟踪 markCancelled。
  const setController = useChatStore((s) => s.setController);  // 从 Hook 取得并跟踪 setController。
  const abortThread = useChatStore((s) => s.abortThread);  // 从 Hook 取得并跟踪 abortThread。

  const runStream = useCallback(  // 从 Hook 取得并跟踪 runStream。
    async <TReq,>(targetThreadId: string, path: string, body: TReq, context: ChatStreamContext) => {
      const controller = new AbortController();  // 计算或保存 controller。
      let runId: string | undefined;  // 补全当前数据结构或表达式的这一项。
      setController(targetThreadId, controller);  // 执行 setController，更新或消费当前数据。
      // 控制器实例是本次连接的写入资格。退出或替换请求后，忽略旧连接回调。
      const isCurrent = () => useChatStore.getState().controllers[targetThreadId] === controller;  // 计算或保存 isCurrent。

      try {  // 执行可能失败的操作并进入相应清理或恢复分支。
        await postSseStream({  // 等待此异步操作完成再继续。
          path,  // 补全当前数据结构或表达式的这一项。
          body,  // 补全当前数据结构或表达式的这一项。
          signal: controller.signal,  // 记录取消请求和停止读流的信号。
          onEvent: (event) => {  // 将 onEvent 交给此控件处理交互。
            if (!isCurrent()) return;  // 仅在当前条件满足时执行后续逻辑。
            // 第一帧携带服务端 run_id；收尾时可据此定位本次运行的诊断记录。
            if (event.event === 'run_start') runId = event.data.run_id;  // 仅在当前条件满足时执行后续逻辑。
            // 同一事件驱动会话状态与可选的诊断回调，各自维护对应的展示数据。
            dispatchEvent(targetThreadId, event);  // 执行 dispatchEvent，更新或消费当前数据。
            onSseEvent?.(targetThreadId, event, context);
          },  // 结束或衔接当前声明、表达式或组件参数。
        });  // 结束或衔接当前声明、表达式或组件参数。
      } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
        if (!isCurrent()) return;  // 仅在当前条件满足时执行后续逻辑。
        // 区分用户主动停止、API 已返回的错误和连接中断，分别更新对应状态。
        if (controller.signal.aborted) {  // 仅在当前条件满足时执行后续逻辑。
          markCancelled(targetThreadId);  // 执行 markCancelled，更新或消费当前数据。
        } else if (err instanceof ApiError) {  // 前面的条件未满足时处理替代路径。
          setStreamError(targetThreadId, err.message);  // 执行 setStreamError，更新或消费当前数据。
        } else {  // 前面的条件未满足时处理替代路径。
          setStreamError(targetThreadId, '流式连接中断，请检查后端服务状态');  // 执行 setStreamError，更新或消费当前数据。
        }  // 结束或衔接当前声明、表达式或组件参数。
      } finally {  // 成功和失败时都回收这次操作占用的状态。
        // 仅当前连接可以清除自身的控制器并发布结束回调，避免旧连接覆盖新连接状态。
        if (isCurrent()) {  // 仅在当前条件满足时执行后续逻辑。
          setController(targetThreadId, undefined);  // 执行 setController，更新或消费当前数据。
          onStreamFinished?.(targetThreadId, runId);  // 补全当前数据结构或表达式的这一项。
        }  // 结束或衔接当前声明、表达式或组件参数。
      }  // 结束或衔接当前声明、表达式或组件参数。
    },  // 结束或衔接当前声明、表达式或组件参数。
    [dispatchEvent, markCancelled, onSseEvent, onStreamFinished, setController, setStreamError],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  // 提交前捕获当前挂载和模型覆盖，并插入乐观用户消息。
  const sendMessage = useCallback(  // 从 Hook 取得并跟踪 sendMessage。
    async (content: string) => {  // 补全当前数据结构或表达式的这一项。
      if (!threadId || useChatStore.getState().controllers[threadId]) return;  // 仅在当前条件满足时执行后续逻辑。
      const trimmed = content.trim();  // 计算或保存 trimmed。
      if (!trimmed) return;  // 仅在当前条件满足时执行后续逻辑。

      pushUserMessage(threadId, trimmed);  // 执行 pushUserMessage，更新或消费当前数据。
      const body: ChatStreamRequest = {  // 计算或保存HTTP 请求正文。
        thread_id: threadId,  // 记录服务端会话 ID。
        message: trimmed,  // 记录用户发出的本轮消息。
        kb_ids: kbIds,  // 提供 kb_ids 的值或类型约束。
        models,  // 补全当前数据结构或表达式的这一项。
      };  // 结束或衔接当前声明、表达式或组件参数。
      await runStream(threadId, '/chat/stream', body, { kind: 'message', prompt: trimmed });
    },  // 结束或衔接当前声明、表达式或组件参数。
    [kbIds, models, pushUserMessage, runStream, threadId],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  // 提交中断 ID 和人工决定，实际执行环境由后端按原轮次恢复。
  const resumeInterrupt = useCallback(  // 从 Hook 取得并跟踪 resumeInterrupt。
    async (interruptId: string, decision: ResumeDecision) => {  // 补全当前数据结构或表达式的这一项。
      if (!threadId) return;
      const { controllers, byThread } = useChatStore.getState();
      if (controllers[threadId]) return;
      const runtime = byThread[threadId];
      // 刷新页面后，待恢复轮次的原始提问由历史消息提供。
      const prompt = runtime?.pendingInterrupt?.interrupt_id === interruptId
        ? runtime.messages.findLast((message) => message.role === 'user')?.content
        : undefined;
      const body: ChatResumeRequest = {  // 计算或保存HTTP 请求正文。
        thread_id: threadId,  // 记录服务端会话 ID。
        interrupt_id: interruptId,  // 记录定位待恢复中断的 ID。
        decision,  // 补全当前数据结构或表达式的这一项。
      };  // 结束或衔接当前声明、表达式或组件参数。
      await runStream(threadId, '/chat/resume', body, { kind: 'resume', interruptId, prompt });
    },  // 结束或衔接当前声明、表达式或组件参数。
    [runStream, threadId],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  // 停止主动取消请求，由连接的统一收尾更新状态。
  const stopStreaming = useCallback(() => {  // 从 Hook 取得并跟踪 stopStreaming。
    if (!threadId) return;  // 仅在当前条件满足时执行后续逻辑。
    abortThread(threadId);  // 执行 abortThread，更新或消费当前数据。
  }, [abortThread, threadId]);  // 补全当前数据结构或表达式的这一项。

  return {  // 返回这一分支计算出的对象。
    sendMessage,  // 补全当前数据结构或表达式的这一项。
    resumeInterrupt,  // 补全当前数据结构或表达式的这一项。
    stopStreaming,  // 补全当前数据结构或表达式的这一项。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
