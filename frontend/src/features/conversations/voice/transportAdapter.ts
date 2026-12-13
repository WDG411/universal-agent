// 实时语音通话传输适配器抽象：
// 统一 LiveKit WebRTC 与经典 SSE/VAD 两条传输通道的启停、静音与打断契约，
// 两者均直接向唯一的 voiceCallReducer 派发状态事件。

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
}

export interface LiveKitAdapterDeps {
  start: (
    params: VoiceTransportStartParams,
    signal?: AbortSignal,
  ) => Promise<VoiceTransportStartResult>;
  stop: () => void;
  setMuted: (muted: boolean) => void;
  interrupt: () => void;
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
}

export interface ClassicSseAdapterDeps {
  unlockAudio: () => void;
  startSession: (isCurrent: () => boolean) => Promise<void>;
  stopSession: () => void;
  interruptStream: () => void;
}

export class ClassicSseTransportAdapter implements VoiceTransportAdapter {
  readonly kind: ActiveVoiceTransport = 'ws';
  readonly label = '经典通道';
  private readonly deps: ClassicSseAdapterDeps;

  constructor(deps: ClassicSseAdapterDeps) {
    this.deps = deps;
  }

  async start(
    _params: VoiceTransportStartParams,
    signal: AbortSignal,
    isCurrent: () => boolean,
  ): Promise<VoiceTransportStartResult> {
    if (signal.aborted || !isCurrent()) {
      return { ok: false, message: '通话已取消' };
    }
    this.deps.unlockAudio();
    void this.deps.startSession(isCurrent);
    return { ok: true };
  }

  stop(): void {
    this.deps.stopSession();
    this.deps.interruptStream();
  }

  setMuted(): void {
    // 经典通道的静音状态由 voiceCallReducer -> useVoiceSession 响应式驱动麦克风开关。
  }

  interrupt(): void {
    this.deps.interruptStream();
  }
}
