// 无 React 依赖的有序语音帧队列播放器：
// 封装单 HTMLAudioElement 复用、自动播放解锁、Base64 解码、音量闪避（Ducking）、
// 代际取消（Generation Guard）以及顺序排空播报逻辑。

import { playVoiceBlob, unlockVoicePlayer } from './playback';

export interface AudioFrame {
  blob: Blob;
  mediaType: string;
}

export interface AudioFrameQueuePlayerOptions {
  onPlayingChange?: (playing: boolean) => void;
  onError?: (message: string) => void;
  createAudio?: () => HTMLAudioElement;
  unlockAudio?: (audio: HTMLAudioElement) => void;
  playBlob?: (audio: HTMLAudioElement, blob: Blob, signal: AbortSignal, speed?: number) => Promise<void>;
}

export function decodeBase64AudioBlob(b64: string, mediaType: string): Blob {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new Blob([bytes], { type: mediaType });
}

export class AudioFrameQueuePlayer {
  private audio: HTMLAudioElement | null = null;
  private queue: AudioFrame[] = [];
  private draining = false;
  private generation = 0;
  private playController: AbortController | null = null;
  private readonly onPlayingChange?: (playing: boolean) => void;
  private readonly onError?: (message: string) => void;
  private readonly createAudio: () => HTMLAudioElement;
  private readonly unlockAudio: (audio: HTMLAudioElement) => void;
  private readonly playBlob: (audio: HTMLAudioElement, blob: Blob, signal: AbortSignal, speed?: number) => Promise<void>;

  constructor(options: AudioFrameQueuePlayerOptions = {}) {
    this.onPlayingChange = options.onPlayingChange;
    this.onError = options.onError;
    this.createAudio = options.createAudio ?? (() => new Audio());
    this.unlockAudio = options.unlockAudio ?? unlockVoicePlayer;
    this.playBlob = options.playBlob ?? playVoiceBlob;
  }

  unlock(): void {
    this.audio ??= this.createAudio();
    this.unlockAudio(this.audio);
  }

  setVolume(volume: number): void {
    if (this.audio) {
      this.audio.volume = Math.max(0, Math.min(1, volume));
    }
  }

  enqueueBase64(audioB64: string, mediaType = 'audio/mpeg'): void {
    try {
      this.enqueueBlob(decodeBase64AudioBlob(audioB64, mediaType), mediaType);
    } catch {
      this.onError?.('语音音频帧解码失败');
    }
  }

  enqueueBlob(blob: Blob, mediaType = 'audio/mpeg'): void {
    this.queue.push({ blob, mediaType });
    void this.drain();
  }

  stop(): void {
    this.generation += 1;
    this.playController?.abort();
    this.playController = null;
    this.queue = [];
    this.draining = false;
    if (this.audio) {
      this.audio.pause();
      this.audio.volume = 1;
    }
    this.onPlayingChange?.(false);
  }

  dispose(): void {
    this.stop();
    if (this.audio) {
      this.audio.pause();
      this.audio.removeAttribute('src');
      this.audio.load();
      this.audio = null;
    }
  }

  private async drain(): Promise<void> {
    if (this.draining) return;
    const gen = this.generation;
    this.draining = true;
    this.onPlayingChange?.(true);
    const audio = this.audio ?? this.createAudio();
    this.audio = audio;

    try {
      while (gen === this.generation && this.queue.length > 0) {
        const frame = this.queue.shift()!;
        const controller = new AbortController();
        this.playController = controller;
        try {
          await this.playBlob(audio, frame.blob, controller.signal, 1);
        } catch (err) {
          if (controller.signal.aborted || gen !== this.generation) break;
          const denied = err instanceof DOMException && err.name === 'NotAllowedError';
          const message = denied
            ? '浏览器阻止了自动播放，请重新开启通话或点击页面'
            : err instanceof Error
              ? err.message
              : '语音播放失败';
          this.onError?.(message);
          this.stop();
          return;
        } finally {
          if (this.playController === controller) {
            this.playController = null;
          }
        }
      }
    } finally {
      if (gen === this.generation) {
        this.draining = false;
        if (this.queue.length === 0) {
          this.onPlayingChange?.(false);
        }
      }
    }
  }
}
