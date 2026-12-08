import { useCallback, useEffect, useRef, useState } from 'react';
import { useChatStore } from '../runtime/store';
import { isVoiceSelectionError, transcribeSpeech } from './api';
import { encodeVoiceWav, microphoneError } from './audio';
import { startVoiceMicrophone, type VoiceMicrophone } from './microphone';

type VoicePhase = 'off' | 'starting' | 'active';

function isChatBusy(threadId?: string) {
  if (!threadId) return false;
  const { byThread, controllers } = useChatStore.getState();
  return Boolean(controllers[threadId] || byThread[threadId]?.status === 'streaming' || byThread[threadId]?.pendingInterrupt);
}

export function useVoiceSession(
  threadId: string | undefined,
  paused: boolean,
  onTranscript: (text: string) => void,
  onAudioUtterance?: (wav: Blob, signal: AbortSignal) => Promise<void>,
) {
  const [phase, setPhase] = useState<VoicePhase>('off');
  const [speaking, setSpeaking] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [error, setError] = useState<string>();
  const session = useRef<AbortController | null>(null);
  const pending = useRef<AbortController | null>(null);
  const handlingStreamUtterance = useRef(false);
  const microphone = useRef<VoiceMicrophone | null>(null);
  const transcriptCallback = useRef(onTranscript);
  const audioUtteranceCallback = useRef(onAudioUtterance);
  const threadIdRef = useRef(threadId);

  useEffect(() => { transcriptCallback.current = onTranscript; }, [onTranscript]);
  useEffect(() => { audioUtteranceCallback.current = onAudioUtterance; }, [onAudioUtterance]);
  useEffect(() => { threadIdRef.current = threadId; }, [threadId]);

  useEffect(() => () => {
    session.current?.abort();
    pending.current?.abort();
    microphone.current = null;
  }, []);

  useEffect(() => {
    microphone.current?.setEnabled(phase === 'active' && !paused && !transcribing);
    // A typed request can start while an utterance is still being recognized.
    if (paused && isChatBusy(threadId) && !handlingStreamUtterance.current) pending.current?.abort();
  }, [paused, phase, threadId, transcribing]);

  const stop = useCallback(() => {
    session.current?.abort();
    pending.current?.abort();
    session.current = null;
    microphone.current = null;
    pending.current = null;
    handlingStreamUtterance.current = false;
    setPhase('off');
    setTranscribing(false);
    setSpeaking(false);
  }, []);

  async function start(modelId: string, isCurrent: () => boolean, onSelectionUnavailable: () => void) {
    if (session.current) return;
    const controller = new AbortController();
    session.current = controller;
    setPhase('starting');
    setError(undefined);

    async function handleUtterance(samples: Float32Array) {
      if (controller.signal.aborted || pending.current || !isCurrent() || isChatBusy(threadIdRef.current)) return;
      const transcription = new AbortController();
      pending.current = transcription;
      // 同步禁用输入，确保 VAD 等状态更新之前得知语段已被接受。
      microphone.current?.setEnabled(false);
      setTranscribing(true);
      setError(undefined);
      try {
        const wav = encodeVoiceWav(samples);
        if (audioUtteranceCallback.current && threadIdRef.current) {
          handlingStreamUtterance.current = true;
          try {
            await audioUtteranceCallback.current(wav, transcription.signal);
          } finally {
            handlingStreamUtterance.current = false;
          }
          return;
        }
        const text = (await transcribeSpeech(modelId, wav, transcription.signal)).trim();
        if (transcription.signal.aborted || controller.signal.aborted || !isCurrent() || isChatBusy(threadIdRef.current)) return;
        if (text) transcriptCallback.current(text);
        else setError('没有识别到文字，请再说一次');
      } catch (err) {
        if (!transcription.signal.aborted && !controller.signal.aborted) {
          if (isVoiceSelectionError(err)) onSelectionUnavailable();
          else setError(err instanceof Error ? err.message : '语音识别失败，请重试');
        }
      } finally {
        if (pending.current === transcription) {
          pending.current = null;
          setTranscribing(false);
        }
      }
    }

    function onFailure(err: unknown) {
      if (controller.signal.aborted) return;
      stop();
      setError(microphoneError(err));
    }

    try {
      const input = await startVoiceMicrophone({
        onSpeaking: setSpeaking,
        onUtterance: (samples) => void handleUtterance(samples),
        onFailure,
      }, controller.signal);
      if (controller.signal.aborted) return;
      microphone.current = input;
      setPhase('active');
    } catch (err) {
      onFailure(err);
    }
  }

  return { phase, speaking, transcribing, error, start, stop };
}
