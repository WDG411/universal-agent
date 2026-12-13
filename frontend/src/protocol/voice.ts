export interface SessionReadyPayload {
  session_id: string;
  output_sample_rate: number;
}

export interface VadStatePayload {
  speaking: boolean;
  amplitude: number;
  turn_complete_prob: number;
}

export interface TranscriptDeltaPayload {
  turn_id: string;
  text: string;
}

export interface SoftPausePayload {
  turn_id: string;
  fade_out_ms: number;
}

export interface HardCancelPayload {
  turn_id: string;
  reason: string;
}

export interface ResumePlaybackPayload {
  turn_id: string;
}

export interface AssistantTokenPayload {
  turn_id: string;
  text: string;
}

export interface TurnDonePayload {
  turn_id: string;
  ttfa_ms: number;
  e2e_ms: number;
}

export interface VoiceErrorPayload {
  code: string;
  message: string;
}

export interface VoiceSignalingBase {
  seq: number;
  timestamp_ms: number;
}

export type VoiceSignalingEvent =
  | (VoiceSignalingBase & { type: 'session_ready'; payload: SessionReadyPayload })
  | (VoiceSignalingBase & { type: 'vad_state'; payload: VadStatePayload })
  | (VoiceSignalingBase & { type: 'transcript_partial'; payload: TranscriptDeltaPayload })
  | (VoiceSignalingBase & { type: 'transcript_final'; payload: TranscriptDeltaPayload })
  | (VoiceSignalingBase & { type: 'soft_pause'; payload: SoftPausePayload })
  | (VoiceSignalingBase & { type: 'hard_cancel'; payload: HardCancelPayload })
  | (VoiceSignalingBase & { type: 'resume_playback'; payload: ResumePlaybackPayload })
  | (VoiceSignalingBase & { type: 'assistant_token'; payload: AssistantTokenPayload })
  | (VoiceSignalingBase & { type: 'turn_done'; payload: TurnDonePayload })
  | (VoiceSignalingBase & { type: 'error'; payload: VoiceErrorPayload });

export type VoiceSignalingEventType = VoiceSignalingEvent['type'];

export const VOICE_SIGNALING_EVENT_TYPES = [
  'session_ready',
  'vad_state',
  'transcript_partial',
  'transcript_final',
  'soft_pause',
  'hard_cancel',
  'resume_playback',
  'assistant_token',
  'turn_done',
  'error',
] as const;

export interface VoiceProfile {
  id: string;
  name: string;
  language: string;
  description: string;
  is_free: boolean;
  is_cloned: boolean;
  sample_rate: number;
}

export interface VoiceSessionTokenRequest {
  conversation_id: string;
  voice_id: string;
  model_id: string;
}

export interface VoiceSessionTokenResponse {
  session_id: string;
  livekit_url: string;
  token: string;
  room_name: string;
  voice_id: string;
  output_sample_rate: number;
}

export class VoiceSignalingDecodeError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = 'VoiceSignalingDecodeError';
    this.code = code;
  }
}

export function assertNeverVoiceEvent(value: never): never {
  throw new VoiceSignalingDecodeError(
    'UNHANDLED_SIGNALING_EVENT',
    `未处理的语音信令类型: ${JSON.stringify(value)}`,
  );
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function readString(obj: Record<string, unknown>, key: string): string {
  const val = obj[key];
  if (typeof val !== 'string') {
    throw new VoiceSignalingDecodeError('INVALID_FIELD', `字段 ${key} 必须为字符串`);
  }
  return val;
}

function readNumber(obj: Record<string, unknown>, key: string): number {
  const val = obj[key];
  if (typeof val !== 'number' || !Number.isFinite(val)) {
    throw new VoiceSignalingDecodeError('INVALID_FIELD', `字段 ${key} 必须为有限数值`);
  }
  return val;
}

function readBoolean(obj: Record<string, unknown>, key: string): boolean {
  const val = obj[key];
  if (typeof val !== 'boolean') {
    throw new VoiceSignalingDecodeError('INVALID_FIELD', `字段 ${key} 必须为布尔值`);
  }
  return val;
}

function extractRawObject(input: unknown): Record<string, unknown> {
  if (input instanceof Uint8Array) {
    const decoded = new TextDecoder().decode(input);
    return extractRawObject(decoded);
  }
  if (typeof input === 'string') {
    try {
      const parsed: unknown = JSON.parse(input);
      return extractRawObject(parsed);
    } catch {
      throw new VoiceSignalingDecodeError('INVALID_JSON', '语音信令 JSON 解析失败');
    }
  }
  if (!isRecord(input)) {
    throw new VoiceSignalingDecodeError('INVALID_ENVELOPE', '语音信令必须为 JSON 对象');
  }
  return input;
}

function resolveTypeAndPayload(
  raw: Record<string, unknown>,
): { type: VoiceSignalingEventType; payload: Record<string, unknown> } {
  // 支持两种线格式：
  // 1. 显式 { type: "soft_pause", payload: { ... } }
  // 2. Protobuf JSON oneof { seq, timestamp_ms, soft_pause: { ... } }
  if (typeof raw.type === 'string') {
    const matched = VOICE_SIGNALING_EVENT_TYPES.find((item) => item === raw.type);
    if (!matched) {
      throw new VoiceSignalingDecodeError('UNKNOWN_EVENT_TYPE', `未知语音信令类型: ${raw.type}`);
    }
    if (!isRecord(raw.payload)) {
      throw new VoiceSignalingDecodeError('INVALID_PAYLOAD', `事件 ${matched} 缺少对象载荷`);
    }
    return { type: matched, payload: raw.payload };
  }

  for (const candidate of VOICE_SIGNALING_EVENT_TYPES) {
    const nested = raw[candidate];
    if (nested !== undefined) {
      if (!isRecord(nested)) {
        throw new VoiceSignalingDecodeError('INVALID_PAYLOAD', `事件 ${candidate} 载荷无效`);
      }
      return { type: candidate, payload: nested };
    }
  }

  throw new VoiceSignalingDecodeError('MISSING_EVENT_TYPE', '语音信令缺少有效事件载荷');
}

export function decodeVoiceSignalingEvent(input: unknown): VoiceSignalingEvent {
  const raw = extractRawObject(input);
  const seq = readNumber(raw, 'seq');
  const timestamp_ms = readNumber(raw, 'timestamp_ms');
  const { type, payload } = resolveTypeAndPayload(raw);

  switch (type) {
    case 'session_ready':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          session_id: readString(payload, 'session_id'),
          output_sample_rate: readNumber(payload, 'output_sample_rate'),
        },
      };
    case 'vad_state':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          speaking: readBoolean(payload, 'speaking'),
          amplitude: readNumber(payload, 'amplitude'),
          turn_complete_prob: readNumber(payload, 'turn_complete_prob'),
        },
      };
    case 'transcript_partial':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
          text: readString(payload, 'text'),
        },
      };
    case 'transcript_final':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
          text: readString(payload, 'text'),
        },
      };
    case 'soft_pause':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
          fade_out_ms: readNumber(payload, 'fade_out_ms'),
        },
      };
    case 'hard_cancel':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
          reason: readString(payload, 'reason'),
        },
      };
    case 'resume_playback':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
        },
      };
    case 'assistant_token':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
          text: readString(payload, 'text'),
        },
      };
    case 'turn_done':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          turn_id: readString(payload, 'turn_id'),
          ttfa_ms: readNumber(payload, 'ttfa_ms'),
          e2e_ms: readNumber(payload, 'e2e_ms'),
        },
      };
    case 'error':
      return {
        seq,
        timestamp_ms,
        type,
        payload: {
          code: readString(payload, 'code'),
          message: readString(payload, 'message'),
        },
      };
    default:
      return assertNeverVoiceEvent(type);
  }
}
