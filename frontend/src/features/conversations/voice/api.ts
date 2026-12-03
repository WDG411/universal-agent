import { useQuery } from '@tanstack/react-query';
import type {
  VoiceConfiguration,
  VoiceDeleteRequest,
  VoiceDeleteResponse,
  VoiceProfile,
  VoicePlaybackRequest,
  VoiceSynthesisRequest,
  VoiceTranscript,
} from '@/protocol/voice';
import { voiceConfigKey } from '@/protocol/voice';
import { ApiError, httpGet, httpPost, httpPostForm, httpPostResponse } from '@/shared/api/http';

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

export function useVoiceConfiguration(accountId: number) {
  return useQuery({
    queryKey: voiceConfigurationKey(accountId),
    queryFn: ({ signal }) => httpGet<VoiceConfiguration>('/voice/config', undefined, signal),
    refetchInterval: (query) => query.state.data?.voices.some((voice) => voice.status === 'pending') ? 3000 : false,
  });
}

export function enrollVoice(modelId: string, name: string, audio: Blob) {
  const form = new FormData();
  form.set('model_id', modelId);
  form.set('name', name);
  form.set('audio', audio, 'voice.wav');
  return httpPostForm<VoiceProfile>('/voice/enroll', form);
}

export function deleteVoice(request: VoiceDeleteRequest) {
  return httpPost<VoiceDeleteRequest, VoiceDeleteResponse>('/voice/delete', request);
}

export async function transcribeSpeech(modelId: string, audio: Blob, signal: AbortSignal) {
  const form = new FormData();
  form.set('model_id', modelId);
  form.set('audio', audio, 'speech.wav');
  return (await httpPostForm<VoiceTranscript>('/voice/transcribe', form, signal)).text;
}

export function previewVoice(target: VoicePlaybackRequest, signal: AbortSignal) {
  return httpPostResponse<VoicePlaybackRequest>('/voice/preview', target, signal);
}

export function synthesizeReply(threadId: string, messageId: string, target: VoicePlaybackRequest, signal: AbortSignal) {
  return httpPostResponse<VoiceSynthesisRequest>('/voice/synthesize', {
    thread_id: threadId,
    message_id: messageId,
    ...target,
  }, signal);
}
