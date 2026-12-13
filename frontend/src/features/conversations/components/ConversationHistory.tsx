// 将扁平消息组织成轮次列表，委托记忆化单轮组件渲染，避免流式输出期间重绘全部历史轮次。

import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import type { ThreadChatRuntime } from '../runtime/reducer';
import type { ChatTurn } from '../turns';
import { ConversationTurnItem } from './ConversationTurnItem';

interface ConversationHistoryProps {
  runtime: ThreadChatRuntime;
  turns: ChatTurn[];
  kbNameMap: Map<string, string>;
}

export function ConversationHistory({ runtime, turns, kbNameMap }: ConversationHistoryProps) {
  const isStreaming = runtime.status === 'streaming';
  const isInterrupted = runtime.pendingInterrupt !== null;
  const pendingInterruptQuestion = runtime.pendingInterrupt?.payload.question;

  return (
    <div className="space-y-7">
      {turns.map((turn, index) => {
        const isLast = index === turns.length - 1;
        const live = isLast && (isStreaming || isInterrupted);
        return (
          <ConversationTurnItem
            key={turn.id}
            turn={turn}
            live={live}
            isStreaming={live && isStreaming}
            isInterrupted={live && isInterrupted}
            pendingInterruptQuestion={live ? pendingInterruptQuestion : undefined}
            kbNameMap={kbNameMap}
          />
        );
      })}

      {isStreaming && !turns.at(-1)?.replies.some(
        (reply) => reply.content.trim() || reply.compliance_violation || reply.progress?.length || reply.tool_calls.length,
      ) && (
        <div className="animate-fade-up flex items-start gap-3.5">
          <BrandLogo size="xs" variant="subtle" className="mt-0.5 animate-pulse rounded-xl" />
          <div className="flex items-center gap-1.5 pt-2">
            <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-blue-400 [animation-delay:-0.2s]" />
            <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-blue-400 [animation-delay:-0.1s]" />
            <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-blue-400" />
          </div>
        </div>
      )}

      {runtime.errorMessage && (
        <div className="animate-fade-up rounded-2xl border border-red-200 bg-red-50/80 px-4 py-3 text-xs text-red-700">
          {runtime.errorMessage}
        </div>
      )}
    </div>
  );
}
