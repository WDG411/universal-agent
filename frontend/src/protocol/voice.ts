// 语音能力 HTTP DTO 与流式语音对话 SSE 事件协议（复用了 events.ts 的校验原语）。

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

export interface VoiceTranscript {
  text: string;
}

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

export type VoiceTransportMode = 'auto' | 'webrtc' | 'ws';

export interface VoiceWebRtcStatus {
  enabled: boolean;
  url: string | null;
  reason: string | null;
}

export interface VoiceWebRtcSessionRequest {
  thread_id?: string | null;
  asr_model_id?: string | null;
  voice_id?: string | null;
  system_model_id?: string | null;
  speed?: number;
  kb_ids?: string[];
  models?: Record<string, string>;
  client_tts?: boolean;
}

export interface VoiceWebRtcSessionResponse {
  url: string;
  room: string;
  token: string;
  identity: string;
}
