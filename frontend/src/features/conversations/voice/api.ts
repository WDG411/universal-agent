import { useQuery } from '@tanstack/react-query';
import type {
  VoiceConfiguration,
  VoiceDeleteRequest,
  VoiceDeleteResponse,
  VoicePlaybackRequest,
  VoiceWebRtcSessionRequest,
  VoiceWebRtcSessionResponse,
} from '@/protocol/voice';
import { voiceConfigKey } from '@/protocol/voice';
import {
  ApiError,
  httpGet,
  httpPost,
  httpPostResponse,
} from '@/shared/api/http';

const selectionErrorCodes = new Set([
  'INVALID_SPEECH_MODEL',
  'SPEECH_MODEL_UNAVAILABLE',
  'VOICE_NOT_FOUND',
  'VOICE_NOT_READY',
]);

export function isVoiceSelectionError(error: unknown): boolean {
  return error instanceof ApiError && selectionErrorCodes.has(error.code);
}

export function voiceConfigurationKey(accountId: number) {
  return [...voiceConfigKey, accountId] as const;
}

export interface UseVoiceConfigurationOptions {
  pollPending?: boolean;
}

export function useVoiceConfiguration(accountId: number, options?: UseVoiceConfigurationOptions) {
  const pollPending = options?.pollPending ?? false;
  return useQuery({
    queryKey: voiceConfigurationKey(accountId),
    queryFn: ({ signal }) => httpGet<VoiceConfiguration>('/voice/config', undefined, signal),
    staleTime: 0,
    refetchInterval: pollPending
      ? (query) => (query.state.data?.voices.some((voice) => voice.status === 'pending') ? 3000 : false)
      : false,
  });
}

export function deleteVoice(request: VoiceDeleteRequest) {
  return httpPost<VoiceDeleteRequest, VoiceDeleteResponse>('/voice/delete', request);
}

export function previewVoice(target: VoicePlaybackRequest, signal: AbortSignal) {
  return httpPostResponse<VoicePlaybackRequest>('/voice/preview', target, signal);
}

export function createVoiceWebRtcSession(request: VoiceWebRtcSessionRequest, signal?: AbortSignal) {
  return httpPost<VoiceWebRtcSessionRequest, VoiceWebRtcSessionResponse>('/voice/sessions', request, signal);
}
