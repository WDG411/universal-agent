// 声明 SSE 可判别联合与共享的人工交互和知识来源类型。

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

// 持久记录检索时的章节和正文证据，供引用历史回放。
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

// 用 event 字段缩小序列化载荷。run_id 标识当前发送或恢复尝试。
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
      };
    };
