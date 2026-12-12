// LiveKit WebRTC 实时语音通话 Hook：
// 通过自托管 LiveKit SFU 建立全双工 Opus 音频通道与可靠 DataChannel 信令，
// 复用浏览器原生 WebRTC AEC/NS/AGC，支持随时打断与无缝回退至经典通道。

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { RemoteTrack, Room } from 'livekit-client';
import type { ModelSelections } from '@/protocol/api';
import { asString, isRecord } from '@/protocol/events';
import { notifyUnauthorized } from '@/shared/api/token';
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
const PLAYOUT_TAIL_MS = 650;

const MIC_CAPTURE_OPTIONS = {
  echoCancellation: true,
  noiseSuppression: true,
  autoGainControl: true,
} as const;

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
  const activeTurnIdRef = useRef<string | undefined>(undefined);
  const mutedRef = useRef(false);
  const aiActiveRef = useRef(false);
  const assistantCaptionRef = useRef('');
  const remoteAudioElRef = useRef<HTMLAudioElement | null>(null);
  const vadTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const vadSourceRef = useRef<MediaStreamAudioSourceNode | null>(null);
  const audioCtxRef = useRef<AudioContext | null>(null);
  const playoutTailTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const startSeqRef = useRef(0);
  const mountedRef = useRef(true);

  const clearPlayoutTailTimer = useCallback(() => {
    if (playoutTailTimerRef.current !== null) {
      clearTimeout(playoutTailTimerRef.current);
      playoutTailTimerRef.current = null;
    }
  }, []);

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

  const resetThreadStreaming = useCallback((targetThreadId?: string) => {
    if (targetThreadId) {
      useChatStore.getState().markCancelled(targetThreadId);
    }
  }, []);

  const stop = useCallback(() => {
    startSeqRef.current += 1;
    mutedRef.current = false;
    activeTurnIdRef.current = undefined;
    clearPlayoutTailTimer();
    stopVadLoop();
    detachRemoteAudio();
    const room = roomRef.current;
    roomRef.current = null;
    if (room) {
      void room.disconnect().catch(() => {});
    }
    aiActiveRef.current = false;
    resetThreadStreaming(threadIdRef.current);
    if (mountedRef.current) {
      setPhase('off');
      setSpeaking(false);
      setIsStreaming(false);
      setIsPlaying(false);
    }
  }, [clearPlayoutTailTimer, detachRemoteAudio, resetThreadStreaming, stopVadLoop]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      stop();
    };
  }, [stop]);

  const startVadMonitor = useCallback((mediaStreamTrack: MediaStreamTrack) => {
    stopVadLoop();
    if (!mountedRef.current) return;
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
          // 不发送 interrupt（服务端 interrupt 会 reset server_vad 并丢弃 200ms 预滚缓冲），
          // 由服务端实时 VAD 保留预滚音频并自动触发打断（回推 audio_abort）。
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

  const setMuted = useCallback((muted: boolean) => {
    mutedRef.current = muted;
    if (muted) {
      stopVadLoop();
      setSpeaking(false);
    }
    const room = roomRef.current;
    if (room) {
      void room.localParticipant.setMicrophoneEnabled(!muted, MIC_CAPTURE_OPTIONS).then((publication) => {
        const localMediaTrack = publication?.track?.mediaStreamTrack;
        if (!muted && !mutedRef.current && mountedRef.current && localMediaTrack && roomRef.current === room) {
          startVadMonitor(localMediaTrack);
        }
      }).catch(() => {});
    }
  }, [startVadMonitor, stopVadLoop]);

  const interrupt = useCallback(() => {
    clearPlayoutTailTimer();
    sendDataJson({ type: 'interrupt' });
    aiActiveRef.current = false;
    setIsStreaming(false);
    setIsPlaying(false);
  }, [clearPlayoutTailTimer, sendDataJson]);

  const resetCaptions = useCallback(() => {
    assistantCaptionRef.current = '';
    setLastTranscript('');
    setAssistantCaption('');
    setError(undefined);
  }, []);

  const start = useCallback(async (
    params: LiveKitVoiceStartParams,
    signal?: AbortSignal,
  ): Promise<{ ok: true } | { ok: false; message: string }> => {
    stop();
    mutedRef.current = false;
    activeTurnIdRef.current = undefined;
    const seq = ++startSeqRef.current;
    const isStale = () => !mountedRef.current || seq !== startSeqRef.current || Boolean(signal?.aborted);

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
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      setPhase('off');
      const message = err instanceof Error ? err.message : '无法建立 LiveKit WebRTC 会话';
      return { ok: false, message };
    }

    if (isStale()) {
      if (mountedRef.current && seq === startSeqRef.current) {
        setPhase('off');
      }
      return { ok: false, message: '通话已取消' };
    }

    let livekit: typeof import('livekit-client');
    try {
      livekit = await import('livekit-client');
    } catch (err) {
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      setPhase('off');
      const message = err instanceof Error ? err.message : '加载 LiveKit SDK 失败';
      return { ok: false, message };
    }

    if (isStale()) {
      if (mountedRef.current && seq === startSeqRef.current) {
        setPhase('off');
      }
      return { ok: false, message: '通话已取消' };
    }

    const { Room: LiveKitRoom, RoomEvent, Track } = livekit;
    const room = new LiveKitRoom({
      adaptiveStream: false,
      dynacast: false,
    });
    roomRef.current = room;

    const cleanupStaleRoom = () => {
      if (roomRef.current === room) {
        stop();
      } else {
        void room.disconnect().catch(() => {});
      }
    };

    room.on(
      RoomEvent.TrackSubscribed,
      (track: RemoteTrack) => {
        if (roomRef.current !== room || !mountedRef.current) return;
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
      if (roomRef.current !== room || !mountedRef.current) return;
      if (track.kind === Track.Kind.Audio) {
        track.detach();
        detachRemoteAudio();
        clearPlayoutTailTimer();
        aiActiveRef.current = false;
        setIsPlaying(false);
      }
    });

    room.on(RoomEvent.DataReceived, (payload: Uint8Array) => {
      if (roomRef.current !== room || !mountedRef.current) return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(textDecoder.decode(payload));
      } catch {
        return;
      }
      if (!isRecord(parsed)) return;
      const type = asString(parsed.type);
      const turnId = asString(parsed.turn_id) ?? undefined;
      const activeThreadId = threadIdRef.current;
      const isStaleTurn = Boolean(turnId && activeTurnIdRef.current && turnId !== activeTurnIdRef.current);

      switch (type) {
        case 'turn_start':
          activeTurnIdRef.current = turnId;
          clearPlayoutTailTimer();
          assistantCaptionRef.current = '';
          setAssistantCaption('');
          setIsStreaming(true);
          aiActiveRef.current = true;
          break;
        case 'vad_state': {
          if (typeof parsed.speaking === 'boolean' && !mutedRef.current && !vadTimerRef.current) {
            setSpeaking(parsed.speaking);
          }
          break;
        }
        case 'transcript': {
          if (isStaleTurn) break;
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
          if (isStaleTurn) break;
          const content = asString(parsed.content);
          if (content) {
            clearPlayoutTailTimer();
            assistantCaptionRef.current += content;
            setAssistantCaption(assistantCaptionRef.current);
            setIsPlaying(true);
            aiActiveRef.current = true;
          }
          break;
        }
        case 'audio_abort':
          if (isStaleTurn) break;
          activeTurnIdRef.current = undefined;
          clearPlayoutTailTimer();
          aiActiveRef.current = false;
          setIsStreaming(false);
          setIsPlaying(false);
          resetThreadStreaming(activeThreadId);
          break;
        case 'done':
          if (isStaleTurn) break;
          activeTurnIdRef.current = undefined;
          setIsStreaming(false);
          clearPlayoutTailTimer();
          // 服务端发送 done 时音频帧刚推入 LiveKit 队列，延迟释放 isPlaying 以覆盖客户端缓冲播完尾音。
          if (aiActiveRef.current) {
            playoutTailTimerRef.current = setTimeout(() => {
              playoutTailTimerRef.current = null;
              if (roomRef.current !== room || !mountedRef.current) return;
              aiActiveRef.current = false;
              setIsPlaying(false);
            }, PLAYOUT_TAIL_MS);
          } else {
            setIsPlaying(false);
          }
          resetThreadStreaming(activeThreadId);
          void queryClient.invalidateQueries({ queryKey: threadQueryKeys.list });
          if (activeThreadId) {
            void queryClient.invalidateQueries({ queryKey: threadQueryKeys.messages(activeThreadId) });
          }
          break;
        case 'error': {
          const code = asString(parsed.code);
          const msg = asString(parsed.message);
          if (msg) setError(msg);
          activeTurnIdRef.current = undefined;
          clearPlayoutTailTimer();
          aiActiveRef.current = false;
          setIsStreaming(false);
          setIsPlaying(false);
          resetThreadStreaming(activeThreadId);
          if (code === 'SESSION_REVOKED') {
            stop();
            notifyUnauthorized();
          }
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
      if (isStale()) {
        cleanupStaleRoom();
        return { ok: false, message: '通话已取消' };
      }

      const publication = await room.localParticipant.setMicrophoneEnabled(
        !mutedRef.current,
        MIC_CAPTURE_OPTIONS,
      );
      if (isStale()) {
        cleanupStaleRoom();
        return { ok: false, message: '通话已取消' };
      }

      const localMediaTrack = publication?.track?.mediaStreamTrack;
      if (localMediaTrack) {
        startVadMonitor(localMediaTrack);
      }

      setPhase('active');
      return { ok: true };
    } catch (err) {
      cleanupStaleRoom();
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      const message = err instanceof Error ? err.message : '连接 LiveKit 语音房间失败';
      return { ok: false, message };
    }
  }, [clearPlayoutTailTimer, detachRemoteAudio, queryClient, resetCaptions, resetThreadStreaming, startVadMonitor, stop]);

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
