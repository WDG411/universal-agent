// 声明 SSE 可判别联合与共享的人工交互和知识来源类型。

export type JsonValue =  // 定义 JsonValue 所使用的字段或可选类型。
  | string  // 允许这一个类型或状态分支。
  | number  // 允许这一个类型或状态分支。
  | boolean  // 允许这一个类型或状态分支。
  | null  // 允许这一个类型或状态分支。
  | JsonValue[]  // 允许这一个类型或状态分支。
  | { [key: string]: JsonValue };  // 允许这一个类型或状态分支。

export type JsonObject = { [key: string]: JsonValue };  // 定义 JsonObject 所使用的字段或可选类型。

// 知识库 SSE 只传通知名称，详细进度由客户端重新获取。
export const KNOWLEDGE_INGESTION_EVENTS = {  // 补全当前数据结构或表达式的这一项。
  ready: 'knowledge_ready',  // 提供 ready 的值或类型约束。
  changed: 'knowledge_changed',  // 提供 changed 的值或类型约束。
} as const;  // 补全当前数据结构或表达式的这一项。

export type InterruptKind = 'approval' | 'edit' | 'input';  // 定义 InterruptKind 所使用的字段或可选类型。

export type DecisionAction = 'approve' | 'reject' | 'edit' | 'input';  // 定义 DecisionAction 所使用的字段或可选类型。

// 持久记录检索时的章节和正文证据，供引用历史回放。
export interface KnowledgeSource {  // 定义 KnowledgeSource 所使用的字段或可选类型。
  parent_id: string;  // 记录引用的父块 ID。
  kb_id: string;  // 记录知识库 ID。
  doc_id: string;  // 记录文档 ID。
  file_name: string;  // 提供 file_name 的值或类型约束。
  section_path: string[];  // 记录证据原文的章节路径。
  content: string;  // 记录面向用户的正文或流片段。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface InterruptPayload {  // 定义 InterruptPayload 所使用的字段或可选类型。
  interrupt_id: string;  // 记录定位待恢复中断的 ID。
  kind: InterruptKind;  // 记录载荷类型标识。
  title: string;  // 记录用于标题或弹窗的简短名称。
  description?: string | null;  // 记录补充控件或业务信息的说明。
  payload: JsonObject;  // 提供 payload 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface ResumeDecision {  // 定义 ResumeDecision 所使用的字段或可选类型。
  action: DecisionAction;  // 提供 action 的值或类型约束。
  data?: JsonObject;  // 提供 data 的值或类型约束。
  reason?: string | null;  // 提供 reason 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export type RunEndStatus = 'completed' | 'interrupted' | 'cancelled' | 'error';  // 定义 RunEndStatus 所使用的字段或可选类型。

// 用 event 字段缩小序列化载荷。run_id 标识当前发送或恢复尝试。
export type AgentSseEvent =  // 定义 AgentSseEvent 所使用的字段或可选类型。
  | {  // 允许这一个类型或状态分支。
      event: 'thread_title';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        thread_id: string;  // 记录服务端会话 ID。
        title: string;  // 记录用于标题或弹窗的简短名称。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'run_start';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        thread_id: string;  // 记录服务端会话 ID。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'node_start';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        node: string;  // 提供 node 的值或类型约束。
        task_id?: string;  // 记录图任务 ID。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'node_end';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        node: string;  // 提供 node 的值或类型约束。
        task_id?: string;  // 记录图任务 ID。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'token';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        message_id: string;  // 提供 message_id 的值或类型约束。
        content: string;  // 记录面向用户的正文或流片段。
        reasoning?: string;  // 提供 reasoning 的值或类型约束。
        provisional?: boolean;  // 提供 provisional 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'answer';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        message_id: string;  // 提供 message_id 的值或类型约束。
        content: string;  // 记录面向用户的正文或流片段。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'message_remove';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        message_id: string;  // 提供 message_id 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'progress';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        message_id: string;  // 提供 message_id 的值或类型约束。
        progress_id: string;  // 提供 progress_id 的值或类型约束。
        text: string;  // 提供 text 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'tool_call';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        tool_call_id: string;  // 提供 tool_call_id 的值或类型约束。
        message_id?: string;  // 提供 message_id 的值或类型约束。
        name: string;  // 提供 name 的值或类型约束。
        args: JsonObject;  // 提供 args 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'tool_result';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        tool_call_id: string;  // 提供 tool_call_id 的值或类型约束。
        name: string;  // 提供 name 的值或类型约束。
        output: string;  // 提供 output 的值或类型约束。
        is_error: boolean;  // 提供 is_error 的值或类型约束。
        sources?: KnowledgeSource[];  // 提供 sources 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'interrupt';  // 提供 event 的值或类型约束。
      data: InterruptPayload & {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'state_update';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        next_nodes: string[];  // 提供 next_nodes 的值或类型约束。
        values: JsonObject;  // 提供 values 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'error';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        code: string;  // 提供 code 的值或类型约束。
        message: string;  // 记录用户发出的本轮消息。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  | {  // 允许这一个类型或状态分支。
      event: 'done';  // 提供 event 的值或类型约束。
      data: {  // 提供 data 的值或类型约束。
        run_id: string;  // 记录本次发送或恢复的执行 ID。
        status: RunEndStatus;  // 记录当前执行或资源状态。
        duration_ms?: number;  // 提供 duration_ms 的值或类型约束。
        final_message_id?: string;
      };  // 结束或衔接当前声明、表达式或组件参数。
    };  // 结束或衔接当前声明、表达式或组件参数。
