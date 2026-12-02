import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import type { VoiceConfiguration, VoiceProfile } from '@/protocol/voice';

export interface VoiceSelection {
  asrId?: string;
  voiceId?: string;
}

interface VoicePreferences {
  byAccount: Record<number, VoiceSelection>;
  select: (accountId: number, selection: VoiceSelection) => void;
}

export const useVoicePreferences = create<VoicePreferences>()(
  persist((set) => ({
    byAccount: {},
    select: (accountId, selection) => set((state) => ({
      byAccount: { ...state.byAccount, [accountId]: { ...state.byAccount[accountId], ...selection } },
    })),
  }), { name: 'learn-agent-voice-preferences' }),
);

export function isVoiceAvailable(voice: VoiceProfile, config: VoiceConfiguration): boolean {
  return voice.status === 'ready' && config.tts_models.some(({ id }) => id === voice.model_id);
}

export function resolveVoiceSelection(config?: VoiceConfiguration, selection?: VoiceSelection): VoiceSelection {
  if (!config) return {};
  const asrId = selection?.asrId;
  const voiceId = selection?.voiceId;
  return {
    asrId: config.asr_models.find(({ id }) => !asrId || id === asrId)?.id,
    voiceId: config.voices.find((voice) => (!voiceId || voice.id === voiceId) && isVoiceAvailable(voice, config))?.id,
  };
}

export function matchesVoiceSelection(left: VoiceSelection, right: VoiceSelection): boolean {
  return left.asrId === right.asrId && left.voiceId === right.voiceId;
}
