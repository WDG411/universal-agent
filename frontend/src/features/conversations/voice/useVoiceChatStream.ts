// 单连接后端直推流式语音对话 Hook：
// 一次 POST /api/voice/chat/stream 完成 ASR 转写（或直接复用语义打断已转写文本）+ voice_graph 流式输出 + 后端直推音频帧，
// 直接向统一的 voiceCallReducer 派发状态事件，并通过 threadSyncFacade 同步会话存储与缓存。

import { useCallback, useEffect, useRef, type Dispatch } from 'react';
import { postFormSseStream } from '@/shared/api/sse';
import { SessionChangedError } from '@/shared/api/token';
import type { ModelSelections } from '@/protocol/api';
import { asString, decodeAgentSseEvent, isRecord } from '@/protocol/events';
import { decodeVoiceSseEvent } from '@/protocol/voice';
import { isCurrentStreamController } from '../runtime/streamRegistry';
import { useThreadSyncFacade } from '../runtime/threadSyncFacade';
import { AudioFrameQueuePlayer } from './audioFrameQueuePlayer';
import type { VoiceCallAction } from './voiceCallReducer';

export interface VoiceTurnParams {
  threadId: string;
  audio?: Blob;
  text?: string;
  asrModelId: string;
  voiceId?: string;
  systemModelId?: string;
  speed: number;
  kbIds: string[];
  models: ModelSelections;
}

function parseLooseErrorMessage(rawData: string): string | null {
  try {
    const parsed: unknown = JSON.parse(rawData);
    return isRecord(parsed) ? asString(parsed.message) : null;
  } catch {
    return null;
  }
}

export function useVoiceChatStream(dispatch: Dispatch<VoiceCallAction>) {
  const threadSync = useThreadSyncFacade();
  const playerRef = useRef<AudioFrameQueuePlayer | null>(null);
  const streamControllerRef = useRef<AbortController | null>(null);
  const assistantCaptionRef = useRef('');

  const getPlayer = useCallback(() => {
    playerRef.current ??= new AudioFrameQueuePlayer({
      onPlayingChange: (playing) => dispatch({ type: 'SET_AI_PLAYING', playing }),
      onError: (error) => dispatch({ type: 'SET_ERROR', error }),
    });
    return playerRef.current;
  }, [dispatch]);

  const unlock = useCallback(() => {
    getPlayer().unlock();
  }, [getPlayer]);

  const setVolume = useCallback((volume: number) => {
    playerRef.current?.setVolume(volume);
  }, []);

  const resetCaptions = useCallback(() => {
    assistantCaptionRef.current = '';
    dispatch({ type: 'RESET_CAPTIONS' });
  }, [dispatch]);

  const stopAudio = useCallback(() => {
    playerRef.current?.stop();
  }, []);

  /** Barge-in 打断：立即停播音频并中止后端 voice_graph 与在途 TTS。 */
  const interrupt = useCallback(() => {
    streamControllerRef.current?.abort();
    streamControllerRef.current = null;
    stopAudio();
    dispatch({ type: 'SET_AI_STREAMING', streaming: false });
  }, [dispatch, stopAudio]);

  const sendVoiceTurn = useCallback(async (params: VoiceTurnParams, externalSignal?: AbortSignal) => {
    if (externalSignal?.aborted) return;

    interrupt();
    const controller = new AbortController();
    streamControllerRef.current = controller;
    const onExternalAbort = () => controller.abort();
    externalSignal?.addEventListener('abort', onExternalAbort, { once: true });

    dispatch({ type: 'SET_ERROR', error: undefined });
    dispatch({ type: 'SET_AI_STREAMING', streaming: true });
    assistantCaptionRef.current = '';
    dispatch({ type: 'SET_ASSISTANT_CAPTION', text: '' });
    if (params.text?.trim()) {
      dispatch({ type: 'SET_TRANSCRIPT', text: params.text.trim() });
    }

    threadSync.setController(params.threadId, controller);

    const form = new FormData();
    if (params.text?.trim()) {
      form.set('text', params.text.trim());
    } else if (params.audio) {
      form.set('audio', params.audio, 'speech.wav');
    }
    form.set('thread_id', params.threadId);
    form.set('asr_model_id', params.asrModelId);
    if (params.voiceId) form.set('voice_id', params.voiceId);
    if (params.systemModelId) form.set('system_model_id', params.systemModelId);
    form.set('speed', String(params.speed));
    form.set('kb_ids', JSON.stringify(params.kbIds));
    form.set('models', JSON.stringify(params.models));

    const player = getPlayer();

    try {
      let receivedDone = false;

      await postFormSseStream({
        path: '/voice/chat/stream',
        formData: form,
        signal: controller.signal,
        onFrame: (raw) => {
          if (controller.signal.aborted) return;

          const voiceEvent = decodeVoiceSseEvent(raw.event, raw.data);
          if (voiceEvent) {
            switch (voiceEvent.event) {
              case 'transcript':
                dispatch({ type: 'SET_TRANSCRIPT', text: voiceEvent.data.text });
                threadSync.pushUserMessage(params.threadId, voiceEvent.data.text);
                break;
              case 'audio_chunk':
                player.enqueueBase64(voiceEvent.data.audio_b64, voiceEvent.data.media_type);
                break;
              case 'audio_abort':
                player.stop();
                break;
              case 'audio_error':
                dispatch({ type: 'SET_ERROR', error: voiceEvent.data.message });
                break;
            }
            return;
          }

          if (raw.event === 'error') {
            const msg = parseLooseErrorMessage(raw.data);
            if (msg) dispatch({ type: 'SET_ERROR', error: msg });
          }

          const chatEvent = decodeAgentSseEvent(raw.event, raw.data);
          if (chatEvent) {
            if (chatEvent.event === 'token' && chatEvent.data.content) {
              assistantCaptionRef.current += chatEvent.data.content;
              dispatch({ type: 'APPEND_ASSISTANT_CAPTION', chunk: chatEvent.data.content });
            } else if (chatEvent.event === 'compliance_violation') {
              assistantCaptionRef.current = '当前回复因内容安全策略已中止播报。';
              dispatch({ type: 'SET_ASSISTANT_CAPTION', text: assistantCaptionRef.current });
            } else if (chatEvent.event === 'done') {
              receivedDone = true;
            }
            threadSync.dispatchEvent(params.threadId, chatEvent);
          } else if (raw.event === 'done') {
            // ASR 前置失败等早退场景下 done 帧不携带 run_id，也视为流正常终结。
            receivedDone = true;
          }
        },
      });

      if (!controller.signal.aborted && !receivedDone) {
        const msg = '语音流意外中断，请重试';
        dispatch({ type: 'SET_ERROR', error: msg });
        threadSync.setStreamError(params.threadId, msg);
      }
    } catch (err) {
      if (err instanceof SessionChangedError) {
        return;
      }
      const ownsController = isCurrentStreamController(params.threadId, controller);
      if (controller.signal.aborted) {
        if (ownsController) threadSync.markCancelled(params.threadId);
      } else {
        const msg = err instanceof Error ? err.message : '语音对话失败，请重试';
        dispatch({ type: 'SET_ERROR', error: msg });
        if (ownsController) threadSync.setStreamError(params.threadId, msg);
      }
    } finally {
      externalSignal?.removeEventListener('abort', onExternalAbort);
      const isCurrentStream = streamControllerRef.current === controller;
      if (isCurrentStream) {
        streamControllerRef.current = null;
        dispatch({ type: 'SET_AI_STREAMING', streaming: false });
      }
      const ownsController = isCurrentStreamController(params.threadId, controller);
      if (ownsController) {
        threadSync.setController(params.threadId, undefined);
        threadSync.invalidateThreadAll(params.threadId);
      }
    }
  }, [dispatch, getPlayer, interrupt, threadSync]);

  useEffect(() => () => {
    streamControllerRef.current?.abort();
    streamControllerRef.current = null;
    playerRef.current?.dispose();
    playerRef.current = null;
  }, []);

  return {
    assistantCaptionRef,
    unlock,
    setVolume,
    resetCaptions,
    sendVoiceTurn,
    interrupt,
  };
}
