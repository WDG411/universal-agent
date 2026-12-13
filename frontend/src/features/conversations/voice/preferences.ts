import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import { pickBestModel } from '@/features/models/autoSelect';
import type { VoiceConfiguration, VoicePlaybackRequest, VoiceProfile, VoiceTransportMode } from '@/protocol/voice';

export interface VoiceSelection {
  asrId?: string;
  voiceId?: string;
  speed?: number;
  transportMode?: VoiceTransportMode;
}

export const VOICE_TRANSPORT_OPTIONS = [
  { value: 'auto', label: '自动（优先 WebRTC，不可用自动回退）' },
  { value: 'webrtc', label: '仅 WebRTC（LiveKit 低延迟）' },
  { value: 'ws', label: '经典通道（兼容模式）' },
] as const;

export function normalizeVoiceTransportMode(mode?: string): VoiceTransportMode {
  if (mode === 'webrtc' || mode === 'ws' || mode === 'auto') return mode;
  return 'auto';
}

export const VOICE_SPEED_OPTIONS = [
  { value: '0.8', label: '0.8×（较慢）' },
  { value: '0.9', label: '0.9×（舒缓）' },
  { value: '1', label: '1.0×（标准）' },
  { value: '1.1', label: '1.1×（轻快）' },
  { value: '1.2', label: '1.2×（较快）' },
  { value: '1.4', label: '1.4×（快速）' },
] as const;

export function normalizeVoiceSpeed(speed?: number): number {
  if (typeof speed !== 'number' || Number.isNaN(speed)) return 1.0;
  return Math.min(1.4, Math.max(0.8, Math.round(speed * 10) / 10));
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
  if (voice.status !== 'ready') return false;
  if (voice.is_local) return true;
  return config.tts_models.some(({ id }) => id === voice.model_id);
}

export function voicePlaybackTarget(config: VoiceConfiguration | undefined, id: string): VoicePlaybackRequest | undefined {
  if (config?.system_voices.some((model) => model.id === id)) return { system_model_id: id };
  if (config?.voices.some((voice) => voice.id === id && isVoiceAvailable(voice, config))) return { voice_id: id };
}

export function resolveVoiceSelection(config?: VoiceConfiguration, selection?: VoiceSelection): VoiceSelection {
  if (!config) return {};
  const asrId = selection?.asrId;
  const voiceId = selection?.voiceId;
  const matchedAsr = asrId ? config.asr_models.find(({ id }) => id === asrId)?.id : undefined;
  return {
    asrId: matchedAsr ?? pickBestModel(config.asr_models)?.id,
    // 已显式选择且仍可用时保持原选择；未配置时优先复用已就绪个人音色，否则按额度/到期/名称自动选最优系统音色。
    voiceId: voiceId
      ? (voicePlaybackTarget(config, voiceId) ? voiceId : undefined)
      : config.voices.find((voice) => isVoiceAvailable(voice, config))?.id ?? pickBestModel(config.system_voices)?.id,
    speed: normalizeVoiceSpeed(selection?.speed),
    transportMode: normalizeVoiceTransportMode(selection?.transportMode),
  };
}

export function matchesVoiceSelection(left: VoiceSelection, right: VoiceSelection): boolean {
  return left.asrId === right.asrId && left.voiceId === right.voiceId;
}
