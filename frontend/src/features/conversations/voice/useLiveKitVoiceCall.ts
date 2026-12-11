// LiveKit WebRTC 实时语音通话 Hook：
// 通过自托管 LiveKit SFU 建立全双工 Opus 音频通道与可靠 DataChannel 信令，
// 复用浏览器原生 WebRTC AEC/NS/AGC，支持随时打断与无缝回退至经典通道。

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { RemoteTrack, Room } from 'livekit-client';
import type { ModelSelections } from '@/protocol/api';
import { asString, isRecord } from '@/protocol/events';
import { threadQueryKeys } from '../api';
import { useChatStore } from '../runtime/store';
import { createVoiceWebRtcSession } from './api';
import type { VoiceCallPhase } from './useVoiceSession';

export interface LiveKitVoiceStartParams {
  threadId: string;
  asrModelId: string;
  voiceId?: string;
  systemModelId?: string;
  speed: number;
  kbIds: string[];
  models: ModelSelections;
}

const VAD_POLL_MS = 60;
const VAD_SPEECH_RMS = 0.022;
const VAD_BARGE_IN_RMS = 0.038;
const VAD_SILENCE_MS = 420;
const VAD_MIN_SPEECH_MS = 220;

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export function useLiveKitVoiceCall() {
  const queryClient = useQueryClient();
  const [phase, setPhase] = useState<VoiceCallPhase>('off');
  const [speaking, setSpeaking] = useState(false);
  const [isStreaming, setIsStreaming] = useState(false);
  const [isPlaying, setIsPlaying] = useState(false);
  const [lastTranscript, setLastTranscript] = useState('');
  const [assistantCaption, setAssistantCaption] = useState('');
  const [error, setError] = useState<string>();

  const roomRef = useRef<Room | null>(null);
  const threadIdRef = useRef<string | undefined>(undefined);
  const mutedRef = useRef(false);
  const aiActiveRef = useRef(false);
  const assistantCaptionRef = useRef('');
  const remoteAudioElRef = useRef<HTMLAudioElement | null>(null);
  const vadTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const vadSourceRef = useRef<MediaStreamAudioSourceNode | null>(null);
  const audioCtxRef = useRef<AudioContext | null>(null);

  const sendDataJson = useCallback((payload: Record<string, unknown>) => {
    const room = roomRef.current;
    if (!room) return;
    try {
      const encoded = textEncoder.encode(JSON.stringify(payload));
      void room.localParticipant.publishData(encoded, { reliable: true });
    } catch {
      // 忽略断开过程中的发送异常
    }
  }, []);

  const stopVadLoop = useCallback(() => {
    if (vadTimerRef.current !== null) {
      clearInterval(vadTimerRef.current);
      vadTimerRef.current = null;
    }
    if (vadSourceRef.current) {
      try {
        vadSourceRef.current.disconnect();
      } catch {
        // 忽略音频节点已断开时的异常
      }
      vadSourceRef.current = null;
    }
    if (audioCtxRef.current) {
      void audioCtxRef.current.close().catch(() => {});
      audioCtxRef.current = null;
    }
  }, []);

  const detachRemoteAudio = useCallback(() => {
    if (remoteAudioElRef.current) {
      remoteAudioElRef.current.pause();
      remoteAudioElRef.current.srcObject = null;
      remoteAudioElRef.current.remove();
      remoteAudioElRef.current = null;
    }
  }, []);

  const stop = useCallback(() => {
    stopVadLoop();
    detachRemoteAudio();
    const room = roomRef.current;
    roomRef.current = null;
    if (room) {
      void room.disconnect().catch(() => {});
    }
    aiActiveRef.current = false;
    setPhase('off');
    setSpeaking(false);
    setIsStreaming(false);
    setIsPlaying(false);
  }, [detachRemoteAudio, stopVadLoop]);

  useEffect(() => () => {
    stop();
  }, [stop]);

  const setMuted = useCallback((muted: boolean) => {
    mutedRef.current = muted;
    const room = roomRef.current;
    if (room) {
      void room.localParticipant.setMicrophoneEnabled(!muted).catch(() => {});
    }
    if (muted) {
      setSpeaking(false);
    }
  }, []);

  const interrupt = useCallback(() => {
    sendDataJson({ type: 'interrupt' });
    aiActiveRef.current = false;
    setIsStreaming(false);
    setIsPlaying(false);
  }, [sendDataJson]);

  const resetCaptions = useCallback(() => {
    assistantCaptionRef.current = '';
    setLastTranscript('');
    setAssistantCaption('');
    setError(undefined);
  }, []);

  const startVadMonitor = useCallback((mediaStreamTrack: MediaStreamTrack) => {
    stopVadLoop();
    const AudioContextCtor = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioContextCtor) return;

    const ctx = new AudioContextCtor();
    audioCtxRef.current = ctx;
    void ctx.resume().catch(() => {});
    const stream = new MediaStream([mediaStreamTrack]);
    const source = ctx.createMediaStreamSource(stream);
    vadSourceRef.current = source;
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 1024;
    source.connect(analyser);

    const timeData = new Float32Array(analyser.fftSize);
    let isCurrentlySpeaking = false;
    let speechStartedAt = 0;
    let lastVoiceAt = 0;

    vadTimerRef.current = setInterval(() => {
      if (mutedRef.current || !roomRef.current) {
        if (isCurrentlySpeaking) {
          isCurrentlySpeaking = false;
          setSpeaking(false);
        }
        return;
      }

      analyser.getFloatTimeDomainData(timeData);
      let sum = 0;
      for (let i = 0; i < timeData.length; i += 1) {
        sum += timeData[i] * timeData[i];
      }
      const rms = Math.sqrt(sum / timeData.length);
      const now = performance.now();
      const threshold = aiActiveRef.current ? VAD_BARGE_IN_RMS : VAD_SPEECH_RMS;

      if (rms >= threshold) {
        lastVoiceAt = now;
        if (!isCurrentlySpeaking) {
          isCurrentlySpeaking = true;
          speechStartedAt = now;
          setSpeaking(true);
          if (aiActiveRef.current) {
            sendDataJson({ type: 'interrupt' });
            aiActiveRef.current = false;
            setIsStreaming(false);
            setIsPlaying(false);
          }
          sendDataJson({ type: 'speech_start' });
        }
      } else if (isCurrentlySpeaking && now - lastVoiceAt >= VAD_SILENCE_MS) {
        const duration = lastVoiceAt - speechStartedAt;
        isCurrentlySpeaking = false;
        setSpeaking(false);
        if (duration >= VAD_MIN_SPEECH_MS) {
          sendDataJson({ type: 'speech_end' });
        }
      }
    }, VAD_POLL_MS);
  }, [sendDataJson, stopVadLoop]);

  const start = useCallback(async (
    params: LiveKitVoiceStartParams,
    signal?: AbortSignal,
  ): Promise<{ ok: true } | { ok: false; message: string }> => {
    stop();
    resetCaptions();
    threadIdRef.current = params.threadId;
    setPhase('connecting');

    const modelsPayload: Record<string, string> = {};
    for (const [role, modelId] of Object.entries(params.models)) {
      if (typeof modelId === 'string' && modelId) {
        modelsPayload[role] = modelId;
      }
    }

    let session;
    try {
      session = await createVoiceWebRtcSession({
        thread_id: params.threadId,
        asr_model_id: params.asrModelId,
        voice_id: params.voiceId ?? null,
        system_model_id: params.systemModelId ?? null,
        speed: params.speed,
        kb_ids: params.kbIds,
        models: modelsPayload,
        client_tts: false,
      }, signal);
    } catch (err) {
      setPhase('off');
      const message = err instanceof Error ? err.message : '无法建立 LiveKit WebRTC 会话';
      return { ok: false, message };
    }

    if (signal?.aborted) {
      setPhase('off');
      return { ok: false, message: '通话已取消' };
    }

    let livekit: typeof import('livekit-client');
    try {
      livekit = await import('livekit-client');
    } catch (err) {
      setPhase('off');
      const message = err instanceof Error ? err.message : '加载 LiveKit SDK 失败';
      return { ok: false, message };
    }

    if (signal?.aborted) {
      setPhase('off');
      return { ok: false, message: '通话已取消' };
    }

    const { Room: LiveKitRoom, RoomEvent, Track } = livekit;
    const room = new LiveKitRoom({
      adaptiveStream: false,
      dynacast: false,
    });
    roomRef.current = room;

    room.on(
      RoomEvent.TrackSubscribed,
      (track: RemoteTrack) => {
        if (track.kind !== Track.Kind.Audio) return;
        detachRemoteAudio();
        const element = track.attach() as HTMLAudioElement;
        element.autoplay = true;
        element.style.display = 'none';
        document.body.appendChild(element);
        remoteAudioElRef.current = element;
        void element.play().catch(() => {});
      },
    );

    room.on(RoomEvent.TrackUnsubscribed, (track: RemoteTrack) => {
      if (track.kind === Track.Kind.Audio) {
        track.detach();
        detachRemoteAudio();
        setIsPlaying(false);
      }
    });

    room.on(RoomEvent.DataReceived, (payload: Uint8Array) => {
      let parsed: unknown;
      try {
        parsed = JSON.parse(textDecoder.decode(payload));
      } catch {
        return;
      }
      if (!isRecord(parsed)) return;
      const type = asString(parsed.type);
      const activeThreadId = threadIdRef.current;

      switch (type) {
        case 'turn_start':
          assistantCaptionRef.current = '';
          setAssistantCaption('');
          setIsStreaming(true);
          aiActiveRef.current = true;
          break;
        case 'transcript': {
          const text = asString(parsed.text)?.trim();
          if (text) {
            setLastTranscript(text);
            if (activeThreadId) {
              useChatStore.getState().pushUserMessage(activeThreadId, text);
            }
          }
          break;
        }
        case 'token': {
          const content = asString(parsed.content);
          if (content) {
            assistantCaptionRef.current += content;
            setAssistantCaption(assistantCaptionRef.current);
            setIsPlaying(true);
            aiActiveRef.current = true;
          }
          break;
        }
        case 'audio_abort':
          aiActiveRef.current = false;
          setIsStreaming(false);
          setIsPlaying(false);
          break;
        case 'done':
          aiActiveRef.current = false;
          setIsStreaming(false);
          setIsPlaying(false);
          void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
          if (activeThreadId) {
            void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(activeThreadId) });
          }
          break;
        case 'error': {
          const msg = asString(parsed.message);
          if (msg) setError(msg);
          aiActiveRef.current = false;
          setIsStreaming(false);
          setIsPlaying(false);
          break;
        }
        default:
          break;
      }
    });

    room.on(RoomEvent.Disconnected, () => {
      if (roomRef.current === room) {
        stop();
      }
    });

    try {
      await room.connect(session.url, session.token);
      if (signal?.aborted) {
        stop();
        return { ok: false, message: '通话已取消' };
      }

      const publication = await room.localParticipant.setMicrophoneEnabled(true, {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      });
      if (signal?.aborted) {
        stop();
        return { ok: false, message: '通话已取消' };
      }

      const localMediaTrack = publication?.track?.mediaStreamTrack;
      if (localMediaTrack) {
        startVadMonitor(localMediaTrack);
      }

      setPhase('active');
      return { ok: true };
    } catch (err) {
      stop();
      const message = err instanceof Error ? err.message : '连接 LiveKit 语音房间失败';
      return { ok: false, message };
    }
  }, [detachRemoteAudio, queryClient, resetCaptions, startVadMonitor, stop]);

  return useMemo(() => ({
    phase,
    speaking,
    isStreaming,
    isPlaying,
    lastTranscript,
    assistantCaption,
    error,
    setError,
    start,
    stop,
    setMuted,
    interrupt,
    resetCaptions,
  }), [
    assistantCaption,
    error,
    interrupt,
    isPlaying,
    isStreaming,
    lastTranscript,
    phase,
    resetCaptions,
    setMuted,
    speaking,
    start,
    stop,
  ]);
}
