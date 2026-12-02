// 聚合同一运行和同一消息的 token。业务事件保留事件粒度，高频分片以合并行呈现。

import type { AgentSseEvent } from '@/protocol/events';  // 复用前后端互通的数据契约。

type TokenData = Extract<AgentSseEvent, { event: 'token' }>['data'];  // 声明 TokenData 的调用入口及其输入约定。
type TokenFragment = Pick<TokenData, 'content' | 'reasoning'>;  // 声明 TokenFragment 的调用入口及其输入约定。

export interface RecordedSseEvent {  // 定义 RecordedSseEvent 所使用的字段或可选类型。
  id: string;  // 提供 id 的值或类型约束。
  timestamp: string;  // 提供 timestamp 的值或类型约束。
  event: AgentSseEvent;  // 提供 event 的值或类型约束。
  tokenBatch?: {  // 提供 tokenBatch 的值或类型约束。
    count: number;  // 提供 count 的值或类型约束。
    fragments: TokenFragment[] | null;  // 提供 fragments 的值或类型约束。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface DiagnosticTurn {
  id: string;
  title: string;
  rows: RecordedSseEvent[];
  latestRunId: string;
  interruptId?: string;
}

// 为检查器缓存设置有限窗口，防止多轮历史分片持续占用内存。
const MAX_ROWS = 200;  // 计算或保存 MAX_ROWS。
const MAX_LIVE_FRAGMENTS = 80;  // 计算或保存 MAX_LIVE_FRAGMENTS。
const TITLE_LENGTH = 30;
const titleSegmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

function turnTitle(prompt?: string): string {
  const text = prompt?.trim().replace(/\s+/g, ' ');
  if (!text) return '未记录用户输入';

  let title = '';
  let length = 0;
  for (const { segment } of titleSegmenter.segment(text)) {
    if (length === TITLE_LENGTH) return `${title.trimEnd()}…`;
    title += segment;
    length += 1;
  }
  return title;
}

export function appendTurnEvent(
  turns: DiagnosticTurn[],
  entry: RecordedSseEvent,
  prompt?: string,
  resumedInterruptId?: string,
): DiagnosticTurn[] {
  const { event } = entry;
  const runId = event.data.run_id;
  let index = turns.findLastIndex((turn) => turn.latestRunId === runId);
  // 人工恢复是一次新的 SSE 运行，凭中断 ID 找回用户最初提交的轮次。
  if (index === -1 && resumedInterruptId !== undefined) {
    index = turns.findLastIndex((turn) => turn.interruptId === resumedInterruptId);
  }

  const previousTurn = turns[index];
  const turn: DiagnosticTurn = {
    id: previousTurn?.id ?? runId,
    title: previousTurn?.title ?? turnTitle(prompt),
    latestRunId: runId,
    interruptId: event.event === 'interrupt' ? event.data.interrupt_id : previousTurn?.interruptId,
    rows: appendEventRow(previousTurn?.rows ?? [], entry),
  };
  if (event.event === 'done' && event.data.status === 'completed') turn.interruptId = undefined;

  const nextTurns = [...turns];
  nextTurns[index === -1 ? turns.length : index] = turn;

  // 保持每个会话原有的 200 条事件行上限，从最早的轮次开始淘汰。
  let remaining = MAX_ROWS;
  for (let turnIndex = nextTurns.length - 1; turnIndex >= 0; turnIndex -= 1) {
    const item = nextTurns[turnIndex];
    if (remaining === 0) return nextTurns.slice(turnIndex + 1);
    if (item.rows.length > remaining) {
      nextTurns[turnIndex] = { ...item, rows: item.rows.slice(-remaining) };
      return nextTurns.slice(turnIndex);
    }
    remaining -= item.rows.length;
  }
  return nextTurns;
}

// 运行结束时释放独立分片，只保存已拼接的内容和累计数量。
export function finishTokenBatches(rows: RecordedSseEvent[], runId: string): RecordedSseEvent[] {  // 声明 finishTokenBatches 的调用入口及其输入约定。
  return rows.map((row) =>  // 以当前分支的结果结束本步骤。
    row.tokenBatch?.fragments && row.event.data.run_id === runId  // 补全当前数据结构或表达式的这一项。
      ? { ...row, tokenBatch: { ...row.tokenBatch, fragments: null } }  // 补全当前数据结构或表达式的这一项。
      : row,  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 以运行与消息 ID 配对同一批 token，普通事件独立追加。
export function appendEventRow(rows: RecordedSseEvent[], entry: RecordedSseEvent): RecordedSseEvent[] {  // 声明 appendEventRow 的调用入口及其输入约定。
  const event = entry.event;  // 计算或保存 event。
  if (event.event !== 'token') {  // 仅在当前条件满足时执行后续逻辑。
    const updated = event.event === 'done' ? finishTokenBatches(rows, event.data.run_id) : rows;  // 计算或保存 updated。
    return [...updated.slice(-MAX_ROWS + 1), entry];  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const { run_id, message_id, content, reasoning } = event.data;  // 补全当前数据结构或表达式的这一项。
  const fragment = { content, reasoning };  // 计算或保存 fragment。
  const index = rows.findLastIndex((row) =>  // 计算或保存 index。
    row.event.event === 'token' && row.event.data.run_id === run_id &&  // 补全当前数据结构或表达式的这一项。
    row.event.data.message_id === message_id,  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。
  if (index === -1) {  // 仅在当前条件满足时执行后续逻辑。
    return [  // 以当前分支的结果结束本步骤。
      ...rows.slice(-MAX_ROWS + 1),  // 展开已有属性，供当前对象或组件复用。
      { ...entry, tokenBatch: { count: 1, fragments: [fragment] } },  // 补全当前数据结构或表达式的这一项。
    ];  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const current = rows[index];  // 计算或保存 current。
  if (current.event.event !== 'token' || !current.tokenBatch) return rows;  // 仅在当前条件满足时执行后续逻辑。
  const previous = current.event.data;  // 计算或保存 previous。
  const { count, fragments } = current.tokenBatch;  // 补全当前数据结构或表达式的这一项。
  const next = [...rows];  // 计算或保存 next。
  next[index] = {  // 补全当前数据结构或表达式的这一项。
    ...current,  // 展开已有属性，供当前对象或组件复用。
    event: {  // 提供 event 的值或类型约束。
      event: 'token',  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id,  // 补全当前数据结构或表达式的这一项。
        message_id,  // 补全当前数据结构或表达式的这一项。
        content: previous.content + content,  // 记录面向用户的正文或流片段。
        reasoning: ((previous.reasoning ?? '') + (reasoning ?? '')) || undefined,  // 提供 reasoning 的值或类型约束。
        provisional: previous.provisional,  // 提供 provisional 的值或类型约束。
      },  // 结束或衔接当前声明、表达式或组件参数。
    },  // 结束或衔接当前声明、表达式或组件参数。
    tokenBatch: {  // 提供 tokenBatch 的值或类型约束。
      count: count + 1,  // 提供 count 的值或类型约束。
      fragments: fragments ? [...fragments.slice(-MAX_LIVE_FRAGMENTS + 1), fragment] : null,  // 提供 fragments 的值或类型约束。
    },  // 结束或衔接当前声明、表达式或组件参数。
  };  // 结束或衔接当前声明、表达式或组件参数。
  return next;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。
