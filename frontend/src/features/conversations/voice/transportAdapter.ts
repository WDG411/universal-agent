// 实时语音通话传输适配器抽象：
// 统一 LiveKit WebRTC 传输通道的启停、静音与打断契约，直接向唯一的 voiceCallReducer 派发状态事件。

import type { ModelSelections } from '@/protocol/api';
import type { ActiveVoiceTransport } from './voiceCallReducer';

export interface VoiceTransportStartParams {
  threadId: string;
  asrModelId: string;
  voiceId?: string;
  systemModelId?: string;
  speed: number;
  kbIds: string[];
  models: ModelSelections;
}

export type VoiceTransportStartResult =
  | { ok: true }
  | { ok: false; message: string };

export interface VoiceSessionConfigUpdate {
  threadId: string;
  voiceId?: string;
  systemModelId?: string;
  speed: number;
  kbIds: string[];
  models: ModelSelections;
}

export interface VoiceTransportAdapter {
  readonly kind: ActiveVoiceTransport;
  readonly label: string;
  start: (
    params: VoiceTransportStartParams,
    signal: AbortSignal,
    isCurrent: () => boolean,
  ) => Promise<VoiceTransportStartResult>;
  stop: () => void;
  setMuted: (muted: boolean) => void;
  interrupt: () => void;
  updateSessionConfig: (config: VoiceSessionConfigUpdate) => void;
  resumeAudioPlayback: () => Promise<void>;
}

export interface LiveKitAdapterDeps {
  start: (
    params: VoiceTransportStartParams,
    signal?: AbortSignal,
  ) => Promise<VoiceTransportStartResult>;
  stop: () => void;
  setMuted: (muted: boolean) => void;
  interrupt: () => void;
  updateSessionConfig: (config: VoiceSessionConfigUpdate) => void;
  resumeAudioPlayback: () => Promise<void>;
}

export class LiveKitTransportAdapter implements VoiceTransportAdapter {
  readonly kind: ActiveVoiceTransport = 'webrtc';
  readonly label = 'WebRTC';
  private readonly deps: LiveKitAdapterDeps;

  constructor(deps: LiveKitAdapterDeps) {
    this.deps = deps;
  }

  async start(
    params: VoiceTransportStartParams,
    signal: AbortSignal,
    isCurrent: () => boolean,
  ): Promise<VoiceTransportStartResult> {
    if (signal.aborted || !isCurrent()) {
      return { ok: false, message: '通话已取消' };
    }
    return this.deps.start(params, signal);
  }

  stop(): void {
    this.deps.stop();
  }

  setMuted(muted: boolean): void {
    this.deps.setMuted(muted);
  }

  interrupt(): void {
    this.deps.interrupt();
  }

  updateSessionConfig(config: VoiceSessionConfigUpdate): void {
    this.deps.updateSessionConfig(config);
  }

  resumeAudioPlayback(): Promise<void> {
    return this.deps.resumeAudioPlayback();
  }
}
