// 单连接后端直推流式语音对话 Hook：
// 一次 POST /api/voice/chat/stream 完成 ASR 转写（或直接复用语义打断已转写文本）+ voice_graph 流式输出 + 后端直推音频帧，
// 同时维护实时字幕、音量闪避（Ducking）以及随时打断（Barge-in）级联取消能力。

import { useCallback, useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ApiError } from '@/shared/api/http';
import { parseSseBlock, type SseFrame } from '@/shared/api/sse';
import { authorizedFetch, SessionChangedError } from '@/shared/api/token';
import { APP_CONFIG } from '@/shared/config/env';
import type { ModelSelections } from '@/protocol/api';
import { decodeAgentSseEvent } from '@/protocol/events';
import { useChatStore } from '../runtime/store';
import { playVoiceBlob, unlockVoicePlayer } from './playback';
import { threadQueryKeys } from '../api';

async function* iterSseFrames(
  body: ReadableStream<Uint8Array>,
  signal: AbortSignal,
): AsyncGenerator<SseFrame> {
  const reader = body.getReader();
  const decoder = new TextDecoder('utf-8');
  let buffer = '';
  try {
    while (!signal.aborted) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      const blocks = buffer.split(/\r?\n\r?\n/);
      buffer = blocks.pop() ?? '';
      for (const block of blocks) {
        const parsed = parseSseBlock(block);
        if (parsed) yield parsed;
      }
    }
    buffer += decoder.decode();
    if (buffer.trim()) {
      const parsed = parseSseBlock(buffer);
      if (parsed) yield parsed;
    }
  } finally {
    reader.releaseLock();
  }
}

function base64ToBlob(b64: string, mediaType: string): Blob {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new Blob([bytes], { type: mediaType });
}

interface AudioFrame {
  blob: Blob;
  mediaType: string;
}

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

export function useVoiceChatStream() {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const queueRef = useRef<AudioFrame[]>([]);
  const queryClient = useQueryClient();
  const drainingRef = useRef(false);
  const drainGenRef = useRef(0);
  const streamControllerRef = useRef<AbortController | null>(null);
  const playControllerRef = useRef<AbortController | null>(null);
  const assistantCaptionRef = useRef('');
  const [isStreaming, setIsStreaming] = useState(false);
  const [isPlaying, setIsPlaying] = useState(false);
  const [lastTranscript, setLastTranscript] = useState('');
  const [assistantCaption, setAssistantCaption] = useState('');
  const [error, setError] = useState<string>();

  const unlock = useCallback(() => {
    audioRef.current ??= new Audio();
    unlockVoicePlayer(audioRef.current);
  }, []);

  const setVolume = useCallback((volume: number) => {
    if (audioRef.current) {
      audioRef.current.volume = Math.max(0, Math.min(1, volume));
    }
  }, []);

  const resetCaptions = useCallback(() => {
    assistantCaptionRef.current = '';
    setLastTranscript('');
    setAssistantCaption('');
    setError(undefined);
  }, []);

  const stopAudio = useCallback(() => {
    drainGenRef.current += 1;
    playControllerRef.current?.abort();
    playControllerRef.current = null;
    queueRef.current = [];
    drainingRef.current = false;
    if (audioRef.current) {
      audioRef.current.volume = 1;
    }
    setIsPlaying(false);
  }, []);

  /** Barge-in 打断：立即停播音频并中止后端 voice_graph 与在途 TTS。 */
  const interrupt = useCallback(() => {
    streamControllerRef.current?.abort();
    streamControllerRef.current = null;
    stopAudio();
    setIsStreaming(false);
  }, [stopAudio]);

  const drainAudio = useCallback(async () => {
    if (drainingRef.current) return;
    const gen = drainGenRef.current;
    drainingRef.current = true;
    setIsPlaying(true);
    const audio = audioRef.current ?? new Audio();
    audioRef.current = audio;

    try {
      while (gen === drainGenRef.current && queueRef.current.length > 0) {
        const frame = queueRef.current.shift()!;
        const controller = new AbortController();
        playControllerRef.current = controller;
        try {
          await playVoiceBlob(audio, frame.blob, controller.signal, 1);
        } catch (err) {
          if (controller.signal.aborted || gen !== drainGenRef.current) break;
          const denied = err instanceof DOMException && err.name === 'NotAllowedError';
          setError(denied ? '浏览器阻止了自动播放，请重新开启通话或点击页面' : err instanceof Error ? err.message : '语音播放失败');
          stopAudio();
          return;
        } finally {
          if (playControllerRef.current === controller) {
            playControllerRef.current = null;
          }
        }
      }
    } finally {
      if (gen === drainGenRef.current) {
        drainingRef.current = false;
        if (queueRef.current.length === 0) {
          setIsPlaying(false);
        }
      }
    }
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

    try {
      const response = await authorizedFetch(`${APP_CONFIG.apiBase}/voice/chat/stream`, {
        method: 'POST',
        body: form,
        signal: controller.signal,
      });
      if (!response.ok) {
        let message = `语音对话请求失败 (${response.status})`;
        try {
          const payload = (await response.json()) as { message?: string };
          if (payload.message) message = payload.message;
        } catch {
          // 忽略非 JSON 错误体
        }
        throw new ApiError(message, response.status);
      }
      if (!response.body) {
        throw new Error('服务端未返回语音事件流');
      }

      let receivedDone = false;
      const safeParse = <T,>(rawData: string): T | null => {
        try {
          return JSON.parse(rawData) as T;
        } catch {
          return null;
        }
      };

      for await (const raw of iterSseFrames(response.body, controller.signal)) {
        if (controller.signal.aborted) break;
        if (raw.event === 'transcript') {
          const parsed = safeParse<{ text?: string }>(raw.data);
          if (parsed?.text) {
            setLastTranscript(parsed.text);
            useChatStore.getState().pushUserMessage(params.threadId, parsed.text);
          }
          continue;
        }
        if (raw.event === 'audio_chunk') {
          const parsed = safeParse<{ media_type?: string; audio_b64?: string }>(raw.data);
          if (parsed?.audio_b64) {
            const mediaType = parsed.media_type ?? 'audio/mpeg';
            queueRef.current.push({ blob: base64ToBlob(parsed.audio_b64, mediaType), mediaType });
            void drainAudio();
          }
          continue;
        }
        if (raw.event === 'audio_abort') {
          stopAudio();
          continue;
        }
        if (raw.event === 'audio_error') {
          const parsed = safeParse<{ message?: string }>(raw.data);
          if (parsed?.message) setError(parsed.message);
          continue;
        }
        if (raw.event === 'error') {
          const parsed = safeParse<{ message?: string }>(raw.data);
          if (parsed?.message) setError(parsed.message);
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
        }
      }
      if (!controller.signal.aborted && !receivedDone) {
        const msg = '语音流意外中断，请重试';
        setError(msg);
        useChatStore.getState().setStreamError(params.threadId, msg);
      }
    } catch (err) {
      if (err instanceof SessionChangedError) {
        return;
      }
      const ownsController = useChatStore.getState().controllers[params.threadId] === controller;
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
      const ownsController = useChatStore.getState().controllers[params.threadId] === controller;
      if (ownsController) {
        useChatStore.getState().setController(params.threadId, undefined);
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(params.threadId) });
        void queryClient.invalidateQueries({ queryKey: threadQueryKeys.state(params.threadId) });
      }
    }
  }, [drainAudio, interrupt, queryClient, stopAudio]);

  useEffect(() => () => {
    interrupt();
    audioRef.current?.pause();
    audioRef.current = null;
  }, [interrupt]);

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
