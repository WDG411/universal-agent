import { useQuery } from '@tanstack/react-query';
import type { ModelSelections } from '@/protocol/api';
import type {
  VoiceBargeInResponse,
  VoiceConfiguration,
  VoiceDeleteRequest,
  VoiceDeleteResponse,
  VoiceProfile,
  VoicePlaybackRequest,
  VoiceTranscript,
  VoiceWebRtcSessionRequest,
  VoiceWebRtcSessionResponse,
  VoiceWebRtcStatus,
} from '@/protocol/voice';
import { voiceConfigKey } from '@/protocol/voice';
import {
  ApiError,
  httpGet,
  httpPost,
  httpPostForm,
  httpPostFormWithProgress,
  httpPostResponse,
  type UploadProgress,
} from '@/shared/api/http';
import { authorizedFetch } from '@/shared/api/token';
import { APP_CONFIG } from '@/shared/config/env';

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

export function importOnnxVoice(
  name: string,
  file: File,
  onProgress?: (progress: UploadProgress) => void,
) {
  const form = new FormData();
  form.set('name', name);
  form.set('package', file, file.name);
  return httpPostFormWithProgress<VoiceProfile>('/voice/import-onnx', form, { onProgress });
}

export async function downloadOnnxVoice(voiceId: string, voiceName: string) {
  const response = await authorizedFetch(`${APP_CONFIG.apiBase}/voice/download/${encodeURIComponent(voiceId)}`, {
    method: 'GET',
  });
  if (!response.ok) {
    throw new ApiError(`下载音色包失败 (${response.status})`, response.status);
  }
  const blob = await response.blob();
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = `${voiceName || 'voice'}.zip`;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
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

export function evaluateVoiceBargeIn(
  asrModelId: string,
  audio: Blob,
  speakingContext: string,
  models: ModelSelections,
  signal: AbortSignal,
) {
  const form = new FormData();
  form.set('asr_model_id', asrModelId);
  form.set('audio', audio, 'barge-in.wav');
  form.set('speaking_context', speakingContext);
  form.set('models', JSON.stringify(models));
  return httpPostForm<VoiceBargeInResponse>('/voice/barge-in', form, signal);
}

export function previewVoice(target: VoicePlaybackRequest, signal: AbortSignal) {
  return httpPostResponse<VoicePlaybackRequest>('/voice/preview', target, signal);
}

export function getVoiceWebRtcStatus(signal?: AbortSignal) {
  return httpGet<VoiceWebRtcStatus>('/voice/webrtc/status', undefined, signal);
}

export function createVoiceWebRtcSession(request: VoiceWebRtcSessionRequest, signal?: AbortSignal) {
  return httpPost<VoiceWebRtcSessionRequest, VoiceWebRtcSessionResponse>('/voice/webrtc/session', request, signal);
}
