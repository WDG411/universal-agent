import type {
  VoiceProfile,
  VoiceSessionTokenRequest,
  VoiceSessionTokenResponse,
} from '@/protocol/voice';
import { apiGet, apiPost } from '@/shared/api/http';

export async function fetchVoiceCatalog(): Promise<VoiceProfile[]> {
  try {
    const result = await apiGet<unknown>('/api/voice/voices');
    if (Array.isArray(result)) {
      return result as VoiceProfile[];
    }
    if (result && typeof result === 'object') {
      const voices = (result as Record<string, unknown>).voices;
      if (Array.isArray(voices)) {
        return voices as VoiceProfile[];
      }
    }
    return [];
  } catch {
    return [];
  }
}

export function createVoiceSessionToken(
  payload: VoiceSessionTokenRequest,
): Promise<VoiceSessionTokenResponse> {
  return apiPost<VoiceSessionTokenResponse>('/api/voice/sessions', payload);
}
