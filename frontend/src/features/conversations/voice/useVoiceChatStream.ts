// 单连接后端直推流式语音对话 Hook：
// 一次 POST /api/voice/chat/stream 完成 ASR 转写（或直接复用语义打断已转写文本）+ voice_graph 流式输出 + 后端直推音频帧，
// 同时维护实时字幕、音量闪避（Ducking）以及随时打断（Barge-in）级联取消能力。

import { useCallback, useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { postFormSseStream } from '@/shared/api/sse';
import { SessionChangedError } from '@/shared/api/token';
import type { ModelSelections } from '@/protocol/api';
import { asString, decodeAgentSseEvent, isRecord } from '@/protocol/events';
import { decodeVoiceSseEvent } from '@/protocol/voice';
import { useChatStore } from '../runtime/store';
import { isCurrentStreamController } from '../runtime/streamRegistry';
import { threadQueryKeys } from '../api';
import { AudioFrameQueuePlayer } from './audioFrameQueuePlayer';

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

export function useVoiceChatStream() {
  const queryClient = useQueryClient();
  const playerRef = useRef<AudioFrameQueuePlayer | null>(null);
  const streamControllerRef = useRef<AbortController | null>(null);
  const assistantCaptionRef = useRef('');
  const [isStreaming, setIsStreaming] = useState(false);
  const [isPlaying, setIsPlaying] = useState(false);
  const [lastTranscript, setLastTranscript] = useState('');
  const [assistantCaption, setAssistantCaption] = useState('');
  const [error, setError] = useState<string>();

  const getPlayer = useCallback(() => {
    playerRef.current ??= new AudioFrameQueuePlayer({
      onPlayingChange: setIsPlaying,
      onError: setError,
    });
    return playerRef.current;
  }, []);

  const unlock = useCallback(() => {
    getPlayer().unlock();
  }, [getPlayer]);

  const setVolume = useCallback((volume: number) => {
    playerRef.current?.setVolume(volume);
  }, []);

  const resetCaptions = useCallback(() => {
    assistantCaptionRef.current = '';
    setLastTranscript('');
    setAssistantCaption('');
    setError(undefined);
  }, []);

  const stopAudio = useCallback(() => {
    playerRef.current?.stop();
  }, []);

  /** Barge-in 打断：立即停播音频并中止后端 voice_graph 与在途 TTS。 */
  const interrupt = useCallback(() => {
    streamControllerRef.current?.abort();
    streamControllerRef.current = null;
    stopAudio();
    setIsStreaming(false);
  }, [stopAudio]);

  const sendVoiceTurn = useCallback(async (params: VoiceTurnParams, externalSignal?: AbortSignal) => {
    if (externalSignal?.aborted) return;

    interrupt();
    const controller = new AbortController();
    streamControllerRef.current = controller;
    const onExternalAbort = () => controller.abort();
    externalSignal?.addEventListener('abort', onExternalAbort, { once: true });

    setError(undefined);
    setIsStreaming(true);
    assistantCaptionRef.current = '';
    setAssistantCaption('');
    if (params.text?.trim()) {
      setLastTranscript(params.text.trim());
    }

    const store = useChatStore.getState();
    store.setController(params.threadId, controller);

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
                setLastTranscript(voiceEvent.data.text);
                useChatStore.getState().pushUserMessage(params.threadId, voiceEvent.data.text);
                break;
              case 'audio_chunk':
                player.enqueueBase64(voiceEvent.data.audio_b64, voiceEvent.data.media_type);
                break;
              case 'audio_abort':
                player.stop();
                break;
              case 'audio_error':
                setError(voiceEvent.data.message);
                break;
            }
            return;
          }

          if (raw.event === 'error') {
            const msg = parseLooseErrorMessage(raw.data);
            if (msg) setError(msg);
          }

          const chatEvent = decodeAgentSseEvent(raw.event, raw.data);
          if (chatEvent) {
            if (chatEvent.event === 'token' && chatEvent.data.content) {
              assistantCaptionRef.current += chatEvent.data.content;
              setAssistantCaption(assistantCaptionRef.current);
            } else if (chatEvent.event === 'compliance_violation') {
              assistantCaptionRef.current = '当前回复因内容安全策略已中止播报。';
              setAssistantCaption(assistantCaptionRef.current);
            } else if (chatEvent.event === 'done') {
              receivedDone = true;
            }
            useChatStore.getState().dispatchEvent(params.threadId, chatEvent);
          } else if (raw.event === 'done') {
            // ASR 前置失败等早退场景下 done 帧不携带 run_id，也视为流正常终结。
            receivedDone = true;
          }
        },
      });

      if (!controller.signal.aborted && !receivedDone) {
        const msg = '语音流意外中断，请重试';
        setError(msg);
        useChatStore.getState().setStreamError(params.threadId, msg);
      }
    } catch (err) {
      if (err instanceof SessionChangedError) {
        return;
      }
      const ownsController = isCurrentStreamController(params.threadId, controller);
      if (controller.signal.aborted) {
        if (ownsController) useChatStore.getState().markCancelled(params.threadId);
      } else {
        const msg = err instanceof Error ? err.message : '语音对话失败，请重试';
        setError(msg);
        if (ownsController) useChatStore.getState().setStreamError(params.threadId, msg);
      }
    } finally {
      externalSignal?.removeEventListener('abort', onExternalAbort);
      const isCurrentStream = streamControllerRef.current === controller;
      if (isCurrentStream) {
        streamControllerRef.current = null;
        setIsStreaming(false);
      }
      const ownsController = isCurrentStreamController(params.threadId, controller);
      if (ownsController) {
        useChatStore.getState().setController(params.threadId, undefined);
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(params.threadId) });
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(params.threadId) });
      }
    }
  }, [getPlayer, interrupt, queryClient]);

  useEffect(() => () => {
    streamControllerRef.current?.abort();
    streamControllerRef.current = null;
    playerRef.current?.dispose();
    playerRef.current = null;
  }, []);

  return {
    isStreaming,
    isPlaying,
    lastTranscript,
    assistantCaption,
    assistantCaptionRef,
    error,
    unlock,
    setVolume,
    resetCaptions,
    sendVoiceTurn,
    interrupt,
  };
}
