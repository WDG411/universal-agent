import type {
  VoiceProfile,
  VoiceSessionTokenRequest,
  VoiceSessionTokenResponse,
} from '@/protocol/voice';
import { apiGet, apiPost } from '@/shared/api/http';

export const DEFAULT_CLONED_VOICES: VoiceProfile[] = [
  {
    id: 'cosyvoice2-zh-female-warm',
    name: '知性女声',
    language: 'zh-CN',
    description: '自然清晰的中文对话克隆音色',
    is_free: true,
    is_cloned: true,
    sample_rate: 24_000,
  },
  {
    id: 'cosyvoice2-zh-male-calm',
    name: '沉稳男声',
    language: 'zh-CN',
    description: '低沉稳定的中文播报克隆音色',
    is_free: true,
    is_cloned: true,
    sample_rate: 24_000,
  },
  {
    id: 'cosyvoice2-bilingual-studio',
    name: '双语助手',
    language: 'zh-EN',
    description: '中英自然切换的实时对话克隆音色',
    is_free: true,
    is_cloned: true,
    sample_rate: 24_000,
  },
];

export async function fetchVoiceCatalog(): Promise<VoiceProfile[]> {
  try {
    const result = await apiGet<VoiceProfile[]>('/api/v2/voice/voices');
    return result.length > 0 ? result : DEFAULT_CLONED_VOICES;
  } catch {
    return DEFAULT_CLONED_VOICES;
  }
}

export function createVoiceSessionToken(
  payload: VoiceSessionTokenRequest,
): Promise<VoiceSessionTokenResponse> {
  return apiPost<VoiceSessionTokenResponse>('/api/v2/voice/sessions', payload);
}
