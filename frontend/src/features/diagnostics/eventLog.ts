// 聚合同一运行和同一消息的 token。业务事件保留事件粒度，高频分片以合并行呈现。

import type { AgentSseEvent } from '@/protocol/events';

type TokenData = Extract<AgentSseEvent, { event: 'token' }>['data'];
type TokenFragment = Pick<TokenData, 'content' | 'reasoning'>;

export interface RecordedSseEvent {
  id: string;
  timestamp: string;
  event: AgentSseEvent;
  tokenBatch?: {
    count: number;
    fragments: TokenFragment[] | null;
  };
}

// 为检查器缓存设置有限窗口，防止多轮历史分片持续占用内存。
const MAX_ROWS = 200;
const MAX_LIVE_FRAGMENTS = 80;

// 运行结束时释放独立分片，只保存已拼接的内容和累计数量。
export function finishTokenBatches(rows: RecordedSseEvent[], runId: string): RecordedSseEvent[] {
  return rows.map((row) =>
    row.tokenBatch?.fragments && row.event.data.run_id === runId
      ? { ...row, tokenBatch: { ...row.tokenBatch, fragments: null } }
      : row,
  );
}

// 以运行与消息 ID 配对同一批 token，普通事件独立追加。
export function appendEventRow(rows: RecordedSseEvent[], entry: RecordedSseEvent): RecordedSseEvent[] {
  const event = entry.event;
  if (event.event !== 'token') {
    const updated = event.event === 'done' ? finishTokenBatches(rows, event.data.run_id) : rows;
    return [...updated.slice(-MAX_ROWS + 1), entry];
  }

  const { run_id, message_id, content, reasoning } = event.data;
  const fragment = { content, reasoning };
  const index = rows.findLastIndex((row) =>
    row.event.event === 'token' && row.event.data.run_id === run_id &&
    row.event.data.message_id === message_id,
  );
  if (index === -1) {
    return [
      ...rows.slice(-MAX_ROWS + 1),
      { ...entry, tokenBatch: { count: 1, fragments: [fragment] } },
    ];
  }

  const current = rows[index];
  if (current.event.event !== 'token' || !current.tokenBatch) return rows;
  const previous = current.event.data;
  const { count, fragments } = current.tokenBatch;
  const next = [...rows];
  next[index] = {
    ...current,
    event: {
      event: 'token',
      data: {
        run_id,
        message_id,
        content: previous.content + content,
        reasoning: ((previous.reasoning ?? '') + (reasoning ?? '')) || undefined,
        provisional: previous.provisional,
      },
    },
    tokenBatch: {
      count: count + 1,
      fragments: fragments ? [...fragments.slice(-MAX_LIVE_FRAGMENTS + 1), fragment] : null,
    },
  };
  return next;
}
