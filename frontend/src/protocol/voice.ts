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
