import type { MessageItem } from '@/protocol/api';

export interface ChatTurn {
  id: string;
  user?: MessageItem;
  replies: MessageItem[];
}

// 新的用户消息开启下一轮，之前的助手消息仍随历史展示。
export function groupTurns(messages: MessageItem[]): ChatTurn[] {
  const turns: ChatTurn[] = [];
  for (const message of messages) {
    if (message.role === 'user') {
      turns.push({ id: message.id, user: message, replies: [] });
    } else {
      if (turns.length === 0) turns.push({ id: message.id, replies: [] });
      turns.at(-1)?.replies.push(message);
    }
  }
  return turns;
}

export function isAnswer(message: MessageItem) {
  if (message.compliance_violation) return true;
  return Boolean(message.content.trim() && !message.tool_calls.length && !message.progress?.length);
}
