// 语音能力 HTTP DTO、流式语音对话 SSE 事件协议与 LiveKit DataChannel 协议解码（复用 events.ts 的校验原语）。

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

export interface VoiceBargeInResponse {
  action: 'interrupt' | 'ignore';
  text: string;
  reason: string;
}

export type VoiceSseEvent =
  | {
      event: 'transcript';
      data: {
        text: string;
      };
    }
  | {
      event: 'audio_chunk';
      data: {
        seq?: number;
        media_type: string;
        audio_b64: string;
      };
    }
  | {
      event: 'audio_abort';
      data: {
        reason?: string;
      };
    }
  | {
      event: 'audio_error';
      data: {
        seq?: number;
        message: string;
      };
    };

type VoiceSseEventMap = {
  [K in VoiceSseEvent['event']]: Extract<VoiceSseEvent, { event: K }>['data'];
};

const VOICE_EVENT_DECODERS: {
  [K in VoiceSseEvent['event']]: (raw: Record<string, unknown>) => VoiceSseEventMap[K] | null;
} = {
  transcript: (raw) => {
    const text = asString(raw.text);
    return text && text.trim() ? { text } : null;
  },
  audio_chunk: (raw) => {
    const audio_b64 = asString(raw.audio_b64);
    if (!audio_b64) return null;
    return {
      seq: asOptionalNumber(raw.seq),
      media_type: asOptionalString(raw.media_type) ?? 'audio/mpeg',
      audio_b64,
    };
  },
  audio_abort: (raw) => ({
    reason: asOptionalString(raw.reason),
  }),
  audio_error: (raw) => {
    const message = asString(raw.message);
    if (!message) return null;
    return {
      seq: asOptionalNumber(raw.seq),
      message,
    };
  },
};

function isKnownVoiceEventName(name: string): name is VoiceSseEvent['event'] {
  return Object.prototype.hasOwnProperty.call(VOICE_EVENT_DECODERS, name);
}

/** 解码并校验语音 SSE 专用帧；非语音事件或畸形载荷返回 null。 */
export function decodeVoiceSseEvent(event: string, rawData: string): VoiceSseEvent | null {
  if (!isKnownVoiceEventName(event)) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawData);
  } catch {
    return null;
  }
  if (!isRecord(parsed)) return null;
  const data = VOICE_EVENT_DECODERS[event](parsed);
  if (!data) return null;
  return { event, data } as VoiceSseEvent;
}

export type VoiceDataChannelEvent =
  | { type: 'session_ready'; thread_id?: string }
  | { type: 'turn_start'; turn_id?: string }
  | { type: 'vad_state'; speaking: boolean; amplitude?: number }
  | { type: 'transcript_partial'; turn_id?: string; text: string }
  | { type: 'transcript'; turn_id?: string; text: string }
  | { type: 'token'; turn_id?: string; message_id?: string; content: string }
  | { type: 'audio_abort'; turn_id?: string; reason?: string }
  | { type: 'done'; turn_id?: string; status?: string }
  | { type: 'error'; code?: string; message?: string }
  | { type: 'pong' };

const dataChannelTextDecoder = new TextDecoder();

/** 解码并校验 LiveKit DataChannel 下行 JSON 帧；未知类型或畸形载荷返回 null。 */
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

  const type = asString(parsed.type);
  if (!type) return null;
  const turn_id = asOptionalString(parsed.turn_id);

  switch (type) {
    case 'session_ready':
      return { type: 'session_ready', thread_id: asOptionalString(parsed.thread_id) };
    case 'turn_start':
      return { type: 'turn_start', turn_id };
    case 'vad_state': {
      if (typeof parsed.speaking !== 'boolean') return null;
      return {
        type: 'vad_state',
        speaking: parsed.speaking,
        amplitude: asOptionalNumber(parsed.amplitude),
      };
    }
    case 'transcript_partial': {
      const text = asString(parsed.text)?.trim();
      if (!text) return null;
      return { type: 'transcript_partial', turn_id, text };
    }
    case 'transcript': {
      const text = asString(parsed.text)?.trim();
      if (!text) return null;
      return { type: 'transcript', turn_id, text };
    }
    case 'token': {
      const content = asString(parsed.content);
      if (!content) return null;
      return {
        type: 'token',
        turn_id,
        message_id: asOptionalString(parsed.message_id),
        content,
      };
    }
    case 'audio_abort':
      return {
        type: 'audio_abort',
        turn_id,
        reason: asOptionalString(parsed.reason),
      };
    case 'done':
      return {
        type: 'done',
        turn_id,
        status: asOptionalString(parsed.status),
      };
    case 'error':
      return {
        type: 'error',
        code: asOptionalString(parsed.code),
        message: asOptionalString(parsed.message),
      };
    case 'pong':
      return { type: 'pong' };
    default:
      return null;
  }
}

export type VoiceTransportMode = 'auto' | 'webrtc' | 'ws';

export interface VoiceWebRtcSessionRequest {
  thread_id?: string | null;
  asr_model_id?: string | null;
  voice_id?: string | null;
  system_model_id?: string | null;
  speed?: number;
  kb_ids?: string[];
  models?: Record<string, string>;
  client_tts?: boolean;
  client_asr?: boolean;
}

export interface VoiceWebRtcSessionResponse {
  url: string;
  room: string;
  token: string;
  identity: string;
}
