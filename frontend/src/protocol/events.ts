// 声明 SSE 可判别联合、穷尽式事件解码表与共享的人工交互和知识来源类型。

export type JsonValue =
  | string
  | number
  | boolean
  | null
  | JsonValue[]
  | { [key: string]: JsonValue };

export type JsonObject = { [key: string]: JsonValue };

// 知识库 SSE 只传通知名称，详细进度由客户端重新获取。
export const KNOWLEDGE_INGESTION_EVENTS = {
  ready: 'knowledge_ready',
  changed: 'knowledge_changed',
} as const;

export type InterruptKind = 'approval' | 'edit' | 'input';

export type DecisionAction = 'approve' | 'reject' | 'edit' | 'input';

export interface KnowledgeSource {
  parent_id: string;
  kb_id: string;
  doc_id: string;
  file_name: string;
  section_path: string[];
  content: string;
}

export interface InterruptPayload {
  interrupt_id: string;
  kind: InterruptKind;
  title: string;
  description?: string | null;
  payload: JsonObject;
}

export interface ResumeDecision {
  action: DecisionAction;
  data?: JsonObject;
  reason?: string | null;
}

export type RunEndStatus = 'completed' | 'interrupted' | 'cancelled' | 'error';

export type AgentSseEvent =
  | {
      event: 'thread_title';
      data: {
        run_id: string;
        thread_id: string;
        title: string;
      };
    }
  | {
      event: 'run_start';
      data: {
        run_id: string;
        thread_id: string;
      };
    }
  | {
      event: 'node_start';
      data: {
        run_id: string;
        node: string;
        task_id?: string;
      };
    }
  | {
      event: 'node_end';
      data: {
        run_id: string;
        node: string;
        task_id?: string;
      };
    }
  | {
      event: 'token';
      data: {
        run_id: string;
        message_id: string;
        content: string;
        reasoning?: string;
        provisional?: boolean;
      };
    }
  | {
      event: 'answer';
      data: {
        run_id: string;
        message_id: string;
        content: string;
      };
    }
  | {
      event: 'message_remove';
      data: {
        run_id: string;
        message_id: string;
      };
    }
  | {
      event: 'compliance_violation';
      data: {
        thread_id?: string;
        run_id: string;
        message_id: string;
        blocked_message_id: string;
        violated_rules: string[];
        reason?: string;
        notice: string;
      };
    }
  | {
      event: 'progress';
      data: {
        run_id: string;
        message_id: string;
        progress_id: string;
        text: string;
      };
    }
  | {
      event: 'tool_call';
      data: {
        run_id: string;
        tool_call_id: string;
        message_id?: string;
        name: string;
        args: JsonObject;
      };
    }
  | {
      event: 'tool_result';
      data: {
        run_id: string;
        tool_call_id: string;
        name: string;
        output: string;
        is_error: boolean;
        sources?: KnowledgeSource[];
      };
    }
  | {
      event: 'interrupt';
      data: InterruptPayload & {
        run_id: string;
      };
    }
  | {
      event: 'state_update';
      data: {
        run_id: string;
        next_nodes: string[];
        values: JsonObject;
      };
    }
  | {
      event: 'error';
      data: {
        run_id: string;
        code: string;
        message: string;
      };
    }
  | {
      event: 'done';
      data: {
        run_id: string;
        status: RunEndStatus;
        duration_ms?: number;
        final_message_id?: string;
      };
    };

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export function asString(value: unknown): string | null {
  return typeof value === 'string' ? value : null;
}

export function asOptionalString(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

export function asOptionalNumber(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

export function asStringArray(value: unknown): string[] | null {
  if (!Array.isArray(value) || !value.every((item) => typeof item === 'string')) return null;
  return value;
}

function asSources(value: unknown): KnowledgeSource[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const items: KnowledgeSource[] = [];
  for (const item of value) {
    if (!isRecord(item)) return undefined;
    const parent_id = asString(item.parent_id);
    const kb_id = asString(item.kb_id);
    const doc_id = asString(item.doc_id);
    const file_name = asString(item.file_name);
    const section_path = asStringArray(item.section_path);
    const content = asString(item.content);
    if (!parent_id || !kb_id || !doc_id || !file_name || !section_path || content === null) {
      return undefined;
    }
    items.push({ parent_id, kb_id, doc_id, file_name, section_path, content });
  }
  return items;
}

function isInterruptKind(value: unknown): value is InterruptKind {
  return value === 'approval' || value === 'edit' || value === 'input';
}

function isRunEndStatus(value: unknown): value is RunEndStatus {
  return value === 'completed' || value === 'interrupted' || value === 'cancelled' || value === 'error';
}

type AgentSseEventMap = {
  [K in AgentSseEvent['event']]: Extract<AgentSseEvent, { event: K }>['data'];
};

// 按事件名穷尽校验载荷；若协议新增事件但遗漏解码器，TypeScript 会在编译阶段直接报错。
const EVENT_DECODERS: {
  [K in AgentSseEvent['event']]: (raw: Record<string, unknown>) => AgentSseEventMap[K] | null;
} = {
  thread_title: (raw) => {
    const run_id = asString(raw.run_id);
    const thread_id = asString(raw.thread_id);
    const title = asString(raw.title);
    return run_id && thread_id && title !== null ? { run_id, thread_id, title } : null;
  },
  run_start: (raw) => {
    const run_id = asString(raw.run_id);
    const thread_id = asString(raw.thread_id);
    return run_id && thread_id ? { run_id, thread_id } : null;
  },
  node_start: (raw) => {
    const run_id = asString(raw.run_id);
    const node = asString(raw.node);
    return run_id && node ? { run_id, node, task_id: asOptionalString(raw.task_id) } : null;
  },
  node_end: (raw) => {
    const run_id = asString(raw.run_id);
    const node = asString(raw.node);
    return run_id && node ? { run_id, node, task_id: asOptionalString(raw.task_id) } : null;
  },
  token: (raw) => {
    const run_id = asString(raw.run_id);
    const message_id = asString(raw.message_id);
    const content = asString(raw.content);
    if (!run_id || !message_id || content === null) return null;
    return {
      run_id,
      message_id,
      content,
      reasoning: asOptionalString(raw.reasoning),
      provisional: typeof raw.provisional === 'boolean' ? raw.provisional : undefined,
    };
  },
  answer: (raw) => {
    const run_id = asString(raw.run_id);
    const message_id = asString(raw.message_id);
    const content = asString(raw.content);
    return run_id && message_id && content !== null ? { run_id, message_id, content } : null;
  },
  message_remove: (raw) => {
    const run_id = asString(raw.run_id);
    const message_id = asString(raw.message_id);
    return run_id && message_id ? { run_id, message_id } : null;
  },
  compliance_violation: (raw) => {
    const run_id = asString(raw.run_id);
    const message_id = asString(raw.message_id);
    const blocked_message_id = asString(raw.blocked_message_id);
    const violated_rules = asStringArray(raw.violated_rules);
    const notice = asString(raw.notice);
    if (!run_id || message_id === null || !blocked_message_id || !violated_rules || !notice) {
      return null;
    }
    return {
      thread_id: asOptionalString(raw.thread_id),
      run_id,
      message_id,
      blocked_message_id,
      violated_rules,
      reason: asOptionalString(raw.reason),
      notice,
    };
  },
  progress: (raw) => {
    const run_id = asString(raw.run_id);
    const message_id = asString(raw.message_id);
    const progress_id = asString(raw.progress_id);
    const text = asString(raw.text);
    return run_id && message_id && progress_id && text !== null
      ? { run_id, message_id, progress_id, text }
      : null;
  },
  tool_call: (raw) => {
    const run_id = asString(raw.run_id);
    const tool_call_id = asString(raw.tool_call_id);
    const name = asString(raw.name);
    if (!run_id || !tool_call_id || !name || !isRecord(raw.args)) return null;
    return {
      run_id,
      tool_call_id,
      message_id: asOptionalString(raw.message_id),
      name,
      args: raw.args as JsonObject,
    };
  },
  tool_result: (raw) => {
    const run_id = asString(raw.run_id);
    const tool_call_id = asString(raw.tool_call_id);
    const name = asString(raw.name);
    const output = asString(raw.output);
    if (!run_id || !tool_call_id || !name || output === null || typeof raw.is_error !== 'boolean') {
      return null;
    }
    return {
      run_id,
      tool_call_id,
      name,
      output,
      is_error: raw.is_error,
      sources: asSources(raw.sources),
    };
  },
  interrupt: (raw) => {
    const run_id = asString(raw.run_id);
    const interrupt_id = asString(raw.interrupt_id);
    const title = asString(raw.title);
    if (!run_id || !interrupt_id || !title || !isInterruptKind(raw.kind) || !isRecord(raw.payload)) {
      return null;
    }
    return {
      run_id,
      interrupt_id,
      kind: raw.kind,
      title,
      description: raw.description === null ? null : asOptionalString(raw.description),
      payload: raw.payload as JsonObject,
    };
  },
  state_update: (raw) => {
    const run_id = asString(raw.run_id);
    const next_nodes = asStringArray(raw.next_nodes);
    if (!run_id || !next_nodes || !isRecord(raw.values)) return null;
    return { run_id, next_nodes, values: raw.values as JsonObject };
  },
  error: (raw) => {
    const run_id = asString(raw.run_id);
    const code = asString(raw.code);
    const message = asString(raw.message);
    return run_id && code && message !== null ? { run_id, code, message } : null;
  },
  done: (raw) => {
    const run_id = asString(raw.run_id);
    if (!run_id || !isRunEndStatus(raw.status)) return null;
    return {
      run_id,
      status: raw.status,
      duration_ms: typeof raw.duration_ms === 'number' ? raw.duration_ms : undefined,
      final_message_id: asOptionalString(raw.final_message_id),
    };
  },
};

function isKnownEventName(name: string): name is AgentSseEvent['event'] {
  return Object.prototype.hasOwnProperty.call(EVENT_DECODERS, name);
}

/** 解码并校验单条对话 SSE 帧；未知事件名保持向前兼容返回 null，畸形已知载荷同样丢弃。 */
export function decodeAgentSseEvent(event: string, rawData: string): AgentSseEvent | null {
  if (!isKnownEventName(event)) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawData);
  } catch {
    return null;
  }
  if (!isRecord(parsed)) return null;
  const data = EVENT_DECODERS[event](parsed);
  if (!data) return null;
  return { event, data } as AgentSseEvent;
}
