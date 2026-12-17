// 语音能力 HTTP DTO 与 LiveKit DataChannel 协议解码（复用 events.ts 的校验原语）。

import { asOptionalNumber, asOptionalString, asString, isRecord } from './events';

export const voiceConfigKey = ['voice', 'config'] as const;

export interface VoiceModelOption {
  id: string;
  label: string;
  is_free?: boolean;
  quota_total?: number | null;
  quota_used?: number;
  quota_remaining?: number | null;
  quota_reset_policy?: string | null;
  quota_expires_at?: string | null;
  quota_exhausted?: boolean;
}

export interface VoiceProfile {
  id: string;
  model_id: string;
  name: string;
  status: 'pending' | 'ready' | 'failed';
  is_local?: boolean;
}

export interface VoiceConfiguration {
  asr_models: VoiceModelOption[];
  tts_models: VoiceModelOption[];
  voices: VoiceProfile[];
  system_voices: VoiceModelOption[];
}

export interface VoiceProfileRequest {
  voice_id: string;
}

export interface VoiceDeleteRequest extends VoiceProfileRequest {
  local_only?: boolean;
}

export interface VoiceDeleteResponse {
  ok: true;
  remote_deleted: boolean;
}

export type VoicePlaybackRequest =
  | { voice_id: string; system_model_id?: never; speed?: number; text?: string }
  | { system_model_id: string; voice_id?: never; speed?: number; text?: string };

interface VoiceDataChannelEnvelopeMeta {
  seq?: number;
  timestamp_ms?: number;
}

export type VoiceDataChannelEvent = VoiceDataChannelEnvelopeMeta &
  (
    | { type: 'session_ready'; thread_id?: string; session_id?: string; output_sample_rate?: number }
    | { type: 'turn_start'; turn_id?: string }
    | { type: 'vad_state'; speaking: boolean; amplitude?: number; turn_complete_prob?: number }
    | { type: 'transcript_partial'; turn_id?: string; text: string }
    | { type: 'transcript_final'; turn_id?: string; text: string }
    | { type: 'assistant_token'; turn_id?: string; message_id?: string; content: string }
    | { type: 'turn_done'; turn_id?: string; status?: string; ttfa_ms?: number; e2e_ms?: number }
    | { type: 'soft_pause'; turn_id?: string; reason?: string; fade_out_ms?: number }
    | { type: 'hard_cancel'; turn_id?: string; reason?: string }
    | { type: 'resume_playback'; turn_id?: string; reason?: string }
    | { type: 'error'; turn_id?: string; code?: string; message?: string }
    | {
        type: 'call_state';
        call_id?: string;
        state: string;
        phone_number?: string;
        contact_name?: string;
        driver?: string;
        reason?: string;
        duration_ms?: number;
      }
    | { type: 'dtmf_sent'; call_id?: string; digit: string }
  );

const dataChannelTextDecoder = new TextDecoder();

function asOptionalInt(value: unknown): number | undefined {
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value === 'string' && value.trim() !== '') {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return undefined;
}

function decodeOneofPayload(
  kind: VoiceDataChannelEvent['type'],
  payload: Record<string, unknown>,
  rootTurnId: string | undefined,
  meta: VoiceDataChannelEnvelopeMeta,
  strictBooleanSpeaking: boolean,
): VoiceDataChannelEvent | null {
  const turn_id = asOptionalString(payload.turn_id) ?? rootTurnId;

  switch (kind) {
    case 'session_ready': {
      const outputSampleRate = asOptionalInt(payload.output_sample_rate);
      return {
        ...meta,
        type: 'session_ready',
        thread_id: asOptionalString(payload.thread_id),
        session_id: asOptionalString(payload.session_id),
        ...(outputSampleRate !== undefined ? { output_sample_rate: outputSampleRate } : {}),
      };
    }
    case 'turn_start':
      return {
        ...meta,
        type: 'turn_start',
        turn_id,
      };
    case 'vad_state': {
      if (strictBooleanSpeaking) {
        if (typeof payload.speaking !== 'boolean') return null;
      } else if (payload.speaking !== undefined && typeof payload.speaking !== 'boolean') {
        return null;
      }
      const turnCompleteProb = asOptionalNumber(payload.turn_complete_prob);
      return {
        ...meta,
        type: 'vad_state',
        speaking: payload.speaking === true,
        amplitude: asOptionalNumber(payload.amplitude) ?? asOptionalNumber(payload.energy),
        ...(turnCompleteProb !== undefined ? { turn_complete_prob: turnCompleteProb } : {}),
      };
    }
    case 'transcript_partial': {
      const text = asString(payload.text)?.trim();
      if (!text) return null;
      return {
        ...meta,
        type: 'transcript_partial',
        turn_id,
        text,
      };
    }
    case 'transcript_final': {
      const text = asString(payload.text)?.trim();
      if (!text) return null;
      return {
        ...meta,
        type: 'transcript_final',
        turn_id,
        text,
      };
    }
    case 'assistant_token': {
      const content =
        asString(payload.content) ?? asString(payload.text) ?? asString(payload.delta);
      if (!content) return null;
      return {
        ...meta,
        type: 'assistant_token',
        turn_id,
        message_id: asOptionalString(payload.message_id),
        content,
      };
    }
    case 'turn_done': {
      const ttfaMs = asOptionalInt(payload.ttfa_ms);
      const e2eMs = asOptionalInt(payload.e2e_ms);
      return {
        ...meta,
        type: 'turn_done',
        turn_id,
        status: asOptionalString(payload.status) ?? asOptionalString(payload.reason),
        ...(ttfaMs !== undefined ? { ttfa_ms: ttfaMs } : {}),
        ...(e2eMs !== undefined ? { e2e_ms: e2eMs } : {}),
      };
    }
    case 'soft_pause': {
      const fadeOutMs = asOptionalInt(payload.fade_out_ms);
      return {
        ...meta,
        type: 'soft_pause',
        turn_id,
        reason: asOptionalString(payload.reason) ?? asOptionalString(payload.hint),
        ...(fadeOutMs !== undefined ? { fade_out_ms: fadeOutMs } : {}),
      };
    }
    case 'hard_cancel':
      return {
        ...meta,
        type: 'hard_cancel',
        turn_id,
        reason: asOptionalString(payload.reason),
      };
    case 'resume_playback':
      return {
        ...meta,
        type: 'resume_playback',
        turn_id,
        reason: asOptionalString(payload.reason),
      };
    case 'error':
      return {
        ...meta,
        type: 'error',
        turn_id,
        code: asOptionalString(payload.code),
        message: asOptionalString(payload.message),
      };
    case 'call_state': {
      const state = asString(payload.state)?.trim();
      if (!state) return null;
      const durationMs = asOptionalInt(payload.duration_ms);
      return {
        ...meta,
        type: 'call_state',
        call_id: asOptionalString(payload.call_id),
        state,
        phone_number: asOptionalString(payload.phone_number),
        contact_name: asOptionalString(payload.contact_name),
        driver: asOptionalString(payload.driver),
        reason: asOptionalString(payload.reason),
        ...(durationMs !== undefined ? { duration_ms: durationMs } : {}),
      };
    }
    case 'dtmf_sent': {
      const digit = asString(payload.digit)?.trim();
      if (!digit) return null;
      return {
        ...meta,
        type: 'dtmf_sent',
        call_id: asOptionalString(payload.call_id),
        digit,
      };
    }
  }
}

const PROTO3_ONEOF_KEYS: readonly VoiceDataChannelEvent['type'][] = [
  'vad_state',
  'turn_start',
  'transcript_partial',
  'transcript_final',
  'assistant_token',
  'turn_done',
  'soft_pause',
  'hard_cancel',
  'resume_playback',
  'session_ready',
  'error',
  'call_state',
  'dtmf_sent',
];

const FLAT_TYPE_ALIASES: Readonly<Record<string, VoiceDataChannelEvent['type']>> = {
  vad_state: 'vad_state',
  turn_start: 'turn_start',
  transcript_partial: 'transcript_partial',
  transcript_final: 'transcript_final',
  transcript: 'transcript_final',
  assistant_token: 'assistant_token',
  token: 'assistant_token',
  turn_done: 'turn_done',
  done: 'turn_done',
  soft_pause: 'soft_pause',
  hard_cancel: 'hard_cancel',
  audio_abort: 'hard_cancel',
  resume_playback: 'resume_playback',
  session_ready: 'session_ready',
  error: 'error',
  call_state: 'call_state',
  dtmf_sent: 'dtmf_sent',
};

/**
 * 解码并校验 LiveKit DataChannel 下行 JSON 帧。
 * 优先解析 voice-media 下发的 Proto3 oneof JSON（根对象含 seq/timestamp_ms 及 11 个 oneof 键之一），
 * 同时兼容扁平 `{ type: ... }` 格式；未知类型或畸形载荷返回 null。
 */
export function decodeVoiceDataChannelEvent(
  payload: Uint8Array | string,
): VoiceDataChannelEvent | null {
  let parsed: unknown;
  try {
    const rawText = typeof payload === 'string' ? payload : dataChannelTextDecoder.decode(payload);
    parsed = JSON.parse(rawText);
  } catch {
    return null;
  }
  if (!isRecord(parsed)) return null;

  const meta: VoiceDataChannelEnvelopeMeta = {};
  const seq = asOptionalInt(parsed.seq);
  const timestampMs = asOptionalInt(parsed.timestamp_ms);
  if (seq !== undefined) meta.seq = seq;
  if (timestampMs !== undefined) meta.timestamp_ms = timestampMs;

  const rootTurnId = asOptionalString(parsed.turn_id);

  // 1. 优先解析 Proto3 oneof 键
  for (const key of PROTO3_ONEOF_KEYS) {
    const inner = parsed[key];
    if (isRecord(inner)) {
      return decodeOneofPayload(key, inner, rootTurnId, meta, false);
    }
  }

  // 2. 兼容扁平 { type: ... } 格式
  const rawType = asString(parsed.type);
  if (!rawType) return null;
  const normalizedType = Object.prototype.hasOwnProperty.call(FLAT_TYPE_ALIASES, rawType)
    ? FLAT_TYPE_ALIASES[rawType]
    : undefined;
  if (!normalizedType) return null;

  return decodeOneofPayload(normalizedType, parsed, rootTurnId, meta, true);
}

export interface VoiceWebRtcSessionRequest {
  thread_id?: string | null;
  asr_model_id?: string | null;
  voice_id?: string | null;
  system_model_id?: string | null;
  speed?: number;
  kb_ids?: string[];
  models?: Record<string, string>;
}

export interface VoiceWebRtcSessionResponse {
  url?: string;
  livekit_url?: string;
  room?: string;
  room_name?: string;
  token: string;
  identity?: string;
  session_id?: string;
}
