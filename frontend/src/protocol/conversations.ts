// 对话线程、消息快照、合规违规标记与流式运行请求 DTO。

import type { InterruptPayload, KnowledgeSource, JsonObject, ResumeDecision } from './events';
import type { ModelSelections } from './models';

export interface ChatThreadItem {
  thread_id: string;
  title: string;
  is_pinned?: boolean;
  pinned_at?: string | null;
  created_at: string;
  updated_at: string;
}

export interface CreateThreadRequest {
  title?: string;
}

export interface RenameThreadRequest {
  thread_id: string;
  title: string;
}

export interface PinThreadRequest {
  thread_id: string;
  pinned: boolean;
}

export interface DeleteThreadRequest {
  thread_id: string;
}

export interface ToolCallItem {
  tool_call_id: string;
  name: string;
  args: JsonObject;
  output?: string | null;
  is_error: boolean;
  sources?: KnowledgeSource[];
}

export interface ProgressItem {
  progress_id: string;
  text: string;
}

export interface ComplianceViolation {
  violated_rules: string[];
  reason?: string;
  notice: string;
}

export interface MessageItem {
  id: string;
  role: 'user' | 'assistant';
  content: string;
  reasoning?: string | null;
  tool_calls: ToolCallItem[];
  progress?: ProgressItem[];
  compliance_violation?: ComplianceViolation | null;
  duration_ms?: number | null;
}

// 历史和未决 HITL 通过同一个快照同步。
export interface ThreadMessagesResponse {
  thread_id: string;
  messages: MessageItem[];
  pending_interrupt: InterruptPayload | null;
}

export interface ThreadStateResponse {
  thread_id: string;
  next_nodes: string[];
  checkpoint_id: string | null;
  values: JsonObject;
}

// 新一轮接收知识库 ID 和可选模型覆盖。
export interface ChatStreamRequest {
  thread_id: string;
  message: string;
  kb_ids?: string[];
  models?: ModelSelections;
  voice_mode?: boolean;
}

// 用中断 ID 定位此前挂起的运行，服务端恢复原轮配置。
export interface ChatResumeRequest {
  thread_id: string;
  interrupt_id: string;
  decision: ResumeDecision;
}
