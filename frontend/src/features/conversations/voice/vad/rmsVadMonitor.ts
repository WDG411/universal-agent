// 语音活动检测（VAD）通用 RMS 能量计算与 Web Audio AnalyserNode 轮询监控器，
// 供 LiveKit WebRTC 与经典语音通话路径复用，避免重复实现音频采样与能量计算。

export function computeRms(samples: Float32Array): number {
  if (samples.length === 0) return 0;
  let sum = 0;
  for (let i = 0; i < samples.length; i += 1) {
    sum += samples[i] * samples[i];
  }
  return Math.sqrt(sum / samples.length);
}

export interface RmsVadMonitorOptions {
  pollMs?: number;
  speechRms?: number;
  bargeInRms?: number;
  silenceMs?: number;
  minSpeechMs?: number;
  fftSize?: number;
  isMuted: () => boolean;
  isAiActive: () => boolean;
  isActive?: () => boolean;
  onSpeakingChange: (speaking: boolean) => void;
  onSpeechStart?: () => void;
  onSpeechEnd?: (durationMs: number) => void;
}

export interface RmsVadMonitorHandle {
  stop: () => void;
}

const DEFAULT_POLL_MS = 60;
const DEFAULT_SPEECH_RMS = 0.022;
const DEFAULT_BARGE_IN_RMS = 0.038;
const DEFAULT_SILENCE_MS = 420;
const DEFAULT_MIN_SPEECH_MS = 220;
const DEFAULT_FFT_SIZE = 1024;

export function startRmsVadMonitor(
  mediaStreamTrack: MediaStreamTrack,
  options: RmsVadMonitorOptions,
): RmsVadMonitorHandle | null {
  const AudioContextCtor =
    window.AudioContext ??
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioContextCtor) return null;

  const pollMs = options.pollMs ?? DEFAULT_POLL_MS;
  const speechRms = options.speechRms ?? DEFAULT_SPEECH_RMS;
  const bargeInRms = options.bargeInRms ?? DEFAULT_BARGE_IN_RMS;
  const silenceMs = options.silenceMs ?? DEFAULT_SILENCE_MS;
  const minSpeechMs = options.minSpeechMs ?? DEFAULT_MIN_SPEECH_MS;
  const fftSize = options.fftSize ?? DEFAULT_FFT_SIZE;

  const ctx = new AudioContextCtor();
  void ctx.resume().catch(() => {});
  const stream = new MediaStream([mediaStreamTrack]);
  const source = ctx.createMediaStreamSource(stream);
  const analyser = ctx.createAnalyser();
  analyser.fftSize = fftSize;
  source.connect(analyser);

  const timeData = new Float32Array(analyser.fftSize);
  let isCurrentlySpeaking = false;
  let speechStartedAt = 0;
  let lastVoiceAt = 0;
  let stopped = false;

  const timer = setInterval(() => {
    if (stopped) return;
    if (options.isMuted() || (options.isActive && !options.isActive())) {
      if (isCurrentlySpeaking) {
        isCurrentlySpeaking = false;
        options.onSpeakingChange(false);
      }
      return;
    }

    analyser.getFloatTimeDomainData(timeData);
    const rms = computeRms(timeData);
    const now = performance.now();
    const threshold = options.isAiActive() ? bargeInRms : speechRms;

    if (rms >= threshold) {
      lastVoiceAt = now;
      if (!isCurrentlySpeaking) {
        isCurrentlySpeaking = true;
        speechStartedAt = now;
        options.onSpeakingChange(true);
        options.onSpeechStart?.();
      }
    } else if (isCurrentlySpeaking && now - lastVoiceAt >= silenceMs) {
      const duration = lastVoiceAt - speechStartedAt;
      isCurrentlySpeaking = false;
      options.onSpeakingChange(false);
      if (duration >= minSpeechMs) {
        options.onSpeechEnd?.(duration);
      }
    }
  }, pollMs);

  return {
    stop: () => {
      if (stopped) return;
      stopped = true;
      clearInterval(timer);
      try {
        source.disconnect();
      } catch {
        // 忽略音频节点已断开时的异常
      }
      void ctx.close().catch(() => {});
    },
  };
}
