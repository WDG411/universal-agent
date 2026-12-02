export const voiceConfigKey = ['voice', 'config'] as const;

export interface VoiceModelOption {
  id: string;
  label: string;
}

export interface VoiceProfile {
  id: string;
  model_id: string;
  name: string;
  status: 'pending' | 'ready' | 'failed';
}

export interface VoiceConfiguration {
  asr_models: VoiceModelOption[];
  tts_models: VoiceModelOption[];
  voices: VoiceProfile[];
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

export interface VoiceSynthesisRequest extends VoiceProfileRequest {
  thread_id: string;
  message_id: string;
}

export interface VoiceTranscript {
  text: string;
}
