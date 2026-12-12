import type { MicVAD } from '@ricky0123/vad-web';
import { MAX_UTTERANCE_SECONDS, openVoiceMicrophone, SPEECH_SAMPLE_RATE, stopMicrophone } from './audio';

interface UtteranceCallbacks {
  onSpeaking: (speaking: boolean) => void;
  onUtterance: (samples: Float32Array) => void;
  onFailure: (error: unknown) => void;
}

export interface VoiceMicrophone {
  setEnabled: (enabled: boolean) => void;
}

export async function startVoiceMicrophone(callbacks: UtteranceCallbacks, signal: AbortSignal): Promise<VoiceMicrophone> {
  const context = new AudioContext();
  const resumed = context.resume();
  const library = import('@ricky0123/vad-web');
  // 两项可能在等待用户授予麦克风权限时先失败。
  void resumed.catch(() => {});
  void library.catch(() => {});

  let vad: MicVAD | undefined;
  let stream: MediaStream | undefined;
  let speechTimer: ReturnType<typeof setTimeout> | undefined;
  let transition = Promise.resolve();
  let enabled = false;
  let utteranceActive = false;
  const finishUtterance = () => {
    clearTimeout(speechTimer);
    speechTimer = undefined;
    utteranceActive = false;
    if (!signal.aborted) callbacks.onSpeaking(false);
  };

  function close() {
    enabled = false;
    clearTimeout(speechTimer);
    if (stream) stopMicrophone(stream);
    stream = undefined;
    const current = vad;
    vad = undefined;
    // 停麦时立即关闭媒体轨道，再等 VAD 完成正在处理的切换。
    void transition
      .then(() => current?.destroy())
      .finally(() => context.state === 'closed' ? undefined : context.close())
      .catch(() => {});
  }

  function changeVad(change: (instance: MicVAD) => Promise<void>) {
    transition = transition.then(async () => {
      if (vad && !signal.aborted) await change(vad);
    }).catch((error: unknown) => {
      if (signal.aborted) return;
      close();
      callbacks.onFailure(error);
    });
  }

  async function ensureListening(instance: MicVAD) {
    if (enabled && !signal.aborted && !instance.listening) await instance.start();
  }

  signal.addEventListener('abort', close, { once: true });
  try {
    signal.throwIfAborted();
    const input = await openVoiceMicrophone();
    stream = input;
    signal.throwIfAborted();
    const tracks = input.getAudioTracks();
    tracks.forEach((track) => { track.enabled = false; });
    await resumed;
    if (context.state === 'suspended') {
      await context.resume().catch(() => {});
    }
    const { MicVAD } = await library;
    signal.throwIfAborted();
    const assets = `${import.meta.env.BASE_URL}voice/`;
    vad = await MicVAD.new({
      model: 'v5',
      baseAssetPath: assets,
      onnxWASMBasePath: assets,
      audioContext: context,
      getStream: async () => input,
      pauseStream: async () => {},
      resumeStream: async () => input,
      ortConfig: (ort) => { ort.env.wasm.numThreads = 1; },
      preSpeechPadMs: 240,
      minSpeechMs: 280,
      redemptionMs: 600,
      submitUserSpeechOnPause: true,
      onSpeechStart: () => {
        if (!enabled || signal.aborted) return;
        utteranceActive = true;
        clearTimeout(speechTimer);
        // 暂停会提交当前语段，避免持续讲话时累积无限长的音频。
        const timer = setTimeout(() => {
          changeVad(async (instance) => {
            if (!enabled || !utteranceActive || speechTimer !== timer) return;
            await instance.pause();
            // 误判或丢弃的语段不会改变 React 状态，仍须恢复监听。
            await ensureListening(instance);
          });
        }, (MAX_UTTERANCE_SECONDS - 1) * 1000);
        speechTimer = timer;
      },
      onSpeechRealStart: () => {
        if (utteranceActive && !signal.aborted) callbacks.onSpeaking(true);
      },
      onVADMisfire: finishUtterance,
      onSpeechEnd: (samples) => {
        const shouldSubmit = enabled && utteranceActive && !signal.aborted;
        finishUtterance();
        if (shouldSubmit) {
          callbacks.onUtterance(samples.subarray(0, SPEECH_SAMPLE_RATE * MAX_UTTERANCE_SECONDS));
        }
      },
    });
    signal.throwIfAborted();
    return {
      setEnabled(active) {
        if (signal.aborted) return;
        enabled = active;
        tracks.forEach((track) => { track.enabled = active; });
        if (!active) {
          finishUtterance();
          if (vad && vad.listening) {
            changeVad(async (instance) => {
              if (!enabled && instance.listening) await instance.pause();
            });
          }
        }
        if (active && vad && !vad.listening) changeVad(ensureListening);
      },
    };
  } catch (error) {
    signal.removeEventListener('abort', close);
    close();
    throw error;
  }
}
