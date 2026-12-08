// 单连接后端直推流式语音对话 Hook：
// 一次 POST /api/voice/chat/stream 完成 ASR 转写 + voice_graph 流式输出 + 后端直推音频帧，
// 前端零二次 HTTP 请求，并支持随时一键打断（Barge-in）级联取消后端生成与本地播报。

import { useCallback, useEffect, useRef, useState } from 'react';
import { ApiError } from '@/shared/api/http';
import { parseSseBlock, type SseFrame } from '@/shared/api/sse';
import { authorizedFetch } from '@/shared/api/token';
import { APP_CONFIG } from '@/shared/config/env';
import type { ModelSelections } from '@/protocol/api';
import { decodeAgentSseEvent } from '@/protocol/events';
import { useChatStore } from '../runtime/store';
import { playVoiceStream, unlockVoicePlayer } from './playback';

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
  audio: Blob;
  asrModelId: string;
  voiceId?: string;
  systemModelId?: string;
  speed: number;
  kbIds: string[];
  models: ModelSelections;
  onRunStarted?: (runId: string) => void;
}

export function useVoiceChatStream() {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const queueRef = useRef<AudioFrame[]>([]);
  const drainingRef = useRef(false);
  const streamControllerRef = useRef<AbortController | null>(null);
  const playControllerRef = useRef<AbortController | null>(null);
  const [isStreaming, setIsStreaming] = useState(false);
  const [isPlaying, setIsPlaying] = useState(false);
  const [error, setError] = useState<string>();

  const unlock = useCallback(() => {
    audioRef.current ??= new Audio();
    unlockVoicePlayer(audioRef.current);
  }, []);

  const stopAudio = useCallback(() => {
    playControllerRef.current?.abort();
    playControllerRef.current = null;
    queueRef.current = [];
    drainingRef.current = false;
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
    drainingRef.current = true;
    setIsPlaying(true);
    const audio = audioRef.current ?? new Audio();
    audioRef.current = audio;

    try {
      while (queueRef.current.length > 0) {
        const frame = queueRef.current.shift()!;
        const controller = new AbortController();
        playControllerRef.current = controller;
        try {
          const fakeResponse = new Response(frame.blob, {
            headers: {
              'content-type': frame.mediaType,
              'x-voice-speed-applied': 'server',
            },
          });
          await playVoiceStream(audio, fakeResponse, controller.signal, 1);
        } catch (err) {
          if (controller.signal.aborted) break;
          const denied = err instanceof DOMException && err.name === 'NotAllowedError';
          setError(denied ? '浏览器阻止了自动播放，请点击朗读或试听' : err instanceof Error ? err.message : '语音播放失败');
          stopAudio();
          return;
        } finally {
          if (playControllerRef.current === controller) {
            playControllerRef.current = null;
          }
        }
      }
    } finally {
      drainingRef.current = false;
      if (queueRef.current.length === 0) {
        setIsPlaying(false);
      }
    }
  }, [stopAudio]);

  const sendVoiceTurn = useCallback(async (params: VoiceTurnParams, externalSignal?: AbortSignal) => {
    interrupt();
    const controller = new AbortController();
    streamControllerRef.current = controller;
    const onExternalAbort = () => controller.abort();
    externalSignal?.addEventListener('abort', onExternalAbort, { once: true });

    setError(undefined);
    setIsStreaming(true);

    const store = useChatStore.getState();
    store.setController(params.threadId, controller);

    const form = new FormData();
    form.set('audio', params.audio, 'speech.wav');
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

      for await (const raw of iterSseFrames(response.body, controller.signal)) {
        if (controller.signal.aborted) break;
        if (raw.event === 'transcript') {
          const parsed = JSON.parse(raw.data) as { text?: string };
          if (parsed.text) {
            useChatStore.getState().pushUserMessage(params.threadId, parsed.text);
          }
          continue;
        }
        if (raw.event === 'audio_chunk') {
          const parsed = JSON.parse(raw.data) as { media_type?: string; audio_b64?: string };
          if (parsed.audio_b64) {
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
          const parsed = JSON.parse(raw.data) as { message?: string };
          if (parsed.message) setError(parsed.message);
          continue;
        }
        if (raw.event === 'error') {
          const parsed = JSON.parse(raw.data) as { message?: string };
          if (parsed.message) setError(parsed.message);
        }
        const chatEvent = decodeAgentSseEvent(raw.event, raw.data);
        if (chatEvent) {
          if (chatEvent.event === 'run_start') {
            params.onRunStarted?.(chatEvent.data.run_id);
          }
          useChatStore.getState().dispatchEvent(params.threadId, chatEvent);
        }
      }
    } catch (err) {
      if (controller.signal.aborted) {
        useChatStore.getState().markCancelled(params.threadId);
      } else {
        const msg = err instanceof Error ? err.message : '语音对话失败，请重试';
        setError(msg);
        useChatStore.getState().setStreamError(params.threadId, msg);
      }
    } finally {
      externalSignal?.removeEventListener('abort', onExternalAbort);
      if (streamControllerRef.current === controller) {
        streamControllerRef.current = null;
      }
      useChatStore.getState().setController(params.threadId, undefined);
      setIsStreaming(false);
    }
  }, [drainAudio, interrupt, stopAudio]);

  useEffect(() => () => {
    interrupt();
    audioRef.current?.pause();
    audioRef.current = null;
  }, [interrupt]);

  return {
    isStreaming,
    isPlaying,
    error,
    unlock,
    sendVoiceTurn,
    interrupt,
  };
}
