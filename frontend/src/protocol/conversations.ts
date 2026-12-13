export type MessageRole = 'user' | 'assistant' | 'system';

export interface CitationRef {
  id: string;
  index: number;
  doc_id: string;
  doc_title: string;
  page_number: number;
  snippet: string;
  score?: number;
}

export interface ComplianceReplacement {
  message_id: string;
  reason_code: string;
  reason_label: string;
  replacement_text: string;
  replaced_at: string;
}

export type HitlDecisionStatus = 'pending' | 'approved' | 'rejected';

export interface HitlApprovalPayload {
  approval_id: string;
  run_id: string;
  tool_name: string;
  summary: string;
  arguments: Record<string, unknown>;
  risk_level: 'low' | 'medium' | 'high';
  status: HitlDecisionStatus;
}

export interface HitlDecisionRequest {
  approval_id: string;
  decision: 'approved' | 'rejected';
  comment?: string;
}

export interface ChatMessage {
  id: string;
  conversation_id: string;
  role: MessageRole;
  content: string;
  created_at: string;
  citations?: CitationRef[];
  compliance?: ComplianceReplacement;
  hitl?: HitlApprovalPayload;
  is_streaming?: boolean;
}

export interface ConversationSummary {
  id: string;
  title: string;
  model_id: string;
  pinned: boolean;
  pinned_at: string | null;
  updated_at: string;
  created_at: string;
  last_message_preview?: string;
}

export interface SendMessageRequest {
  conversation_id: string;
  content: string;
  model_id: string;
  kb_ids?: string[];
}

export type ChatSseEvent =
  | {
      type: 'run_started';
      run_id: string;
      message_id: string;
    }
  | {
      type: 'delta';
      message_id: string;
      text: string;
    }
  | {
      type: 'citation';
      message_id: string;
      citation: CitationRef;
    }
  | {
      type: 'hitl_request';
      message_id: string;
      payload: HitlApprovalPayload;
    }
  | {
      type: 'compliance_replaced';
      message_id: string;
      compliance: ComplianceReplacement;
    }
  | {
      type: 'run_completed';
      run_id: string;
      message_id: string;
      finish_reason?: string;
    }
  | {
      type: 'error';
      code: string;
      message: string;
    };

export interface ModelOption {
  id: string;
  label: string;
  provider: string;
  is_free: boolean;
  context_window: number;
  supports_vision?: boolean;
}
