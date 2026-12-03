import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import type { VoiceConfiguration, VoicePlaybackRequest, VoiceProfile } from '@/protocol/voice';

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

export function voicePlaybackTarget(config: VoiceConfiguration | undefined, id: string): VoicePlaybackRequest | undefined {
  if (config?.system_voices.some((model) => model.id === id)) return { system_model_id: id };
  if (config?.voices.some((voice) => voice.id === id && isVoiceAvailable(voice, config))) return { voice_id: id };
}

export function resolveVoiceSelection(config?: VoiceConfiguration, selection?: VoiceSelection): VoiceSelection {
  if (!config) return {};
  const asrId = selection?.asrId;
  const voiceId = selection?.voiceId;
  return {
    asrId: config.asr_models.find(({ id }) => !asrId || id === asrId)?.id,
    // Keep the previous preference semantics. An explicitly selected but disabled
    // voice requires a new choice, while a new account can start with a system voice.
    voiceId: voiceId
      ? (voicePlaybackTarget(config, voiceId) ? voiceId : undefined)
      : config.voices.find((voice) => isVoiceAvailable(voice, config))?.id ?? config.system_voices[0]?.id,
  };
}

export function matchesVoiceSelection(left: VoiceSelection, right: VoiceSelection): boolean {
  return left.asrId === right.asrId && left.voiceId === right.voiceId;
}
