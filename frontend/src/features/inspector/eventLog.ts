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

const MAX_ROWS = 200;
const MAX_LIVE_FRAGMENTS = 80;

export function finishTokenBatches(rows: RecordedSseEvent[], runId: string): RecordedSseEvent[] {
  return rows.map((row) =>
    row.tokenBatch?.fragments && row.event.data.run_id === runId
      ? { ...row, tokenBatch: { ...row.tokenBatch, fragments: null } }
      : row,
  );
}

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
