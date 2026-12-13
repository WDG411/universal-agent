// LiveKit WebRTC 实时语音通话 Hook：
// 通过自托管 LiveKit SFU 建立全双工 Opus 音频通道与可靠 DataChannel 信令，
// 复用浏览器原生 WebRTC AEC/NS/AGC，由服务端 Silero VAD + Two-Pass ASR 统一驱动实时预览字幕与句尾高精度精修，
// 并将全部状态事件直接派发至统一的 voiceCallReducer。

import { useCallback, useEffect, useMemo, useRef, type Dispatch } from 'react';
import type { RemoteTrack, Room } from 'livekit-client';
import { decodeVoiceDataChannelEvent } from '@/protocol/voice';
import { notifyUnauthorized } from '@/shared/api/token';
import { useThreadSyncFacade } from '../runtime/threadSyncFacade';
import { createVoiceWebRtcSession } from './api';
import type { VoiceTransportStartParams, VoiceTransportStartResult } from './transportAdapter';
import type { VoiceCallAction } from './voiceCallReducer';

export type LiveKitVoiceStartParams = VoiceTransportStartParams;

const PLAYOUT_TAIL_MS = 350;

const MIC_CAPTURE_OPTIONS = {
  echoCancellation: true,
  noiseSuppression: true,
  autoGainControl: true,
} as const;

const textEncoder = new TextEncoder();

export function useLiveKitVoiceCall(dispatch: Dispatch<VoiceCallAction>) {
  const threadSync = useThreadSyncFacade();

  const roomRef = useRef<Room | null>(null);
  const threadIdRef = useRef<string | undefined>(undefined);
  const activeTurnIdRef = useRef<string | undefined>(undefined);
  const mutedRef = useRef(false);
  const aiActiveRef = useRef(false);
  const remoteTrackRef = useRef<RemoteTrack | null>(null);
  const remoteAudioElRef = useRef<HTMLAudioElement | null>(null);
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

  const detachRemoteAudio = useCallback(() => {
    const el = remoteAudioElRef.current;
    const track = remoteTrackRef.current;
    remoteAudioElRef.current = null;
    remoteTrackRef.current = null;
    if (el) {
      track?.detach(el);
      el.pause();
      el.srcObject = null;
      el.removeAttribute('src');
      el.load();
      el.remove();
    } else if (track) {
      track.detach();
    }
  }, []);

  const stop = useCallback(() => {
    startSeqRef.current += 1;
    mutedRef.current = false;
    activeTurnIdRef.current = undefined;
    clearPlayoutTailTimer();
    detachRemoteAudio();
    const room = roomRef.current;
    roomRef.current = null;
    if (room) {
      room.removeAllListeners();
      void room.disconnect().catch(() => {});
    }
    aiActiveRef.current = false;
    threadSync.markCancelled(threadIdRef.current);
  }, [clearPlayoutTailTimer, detachRemoteAudio, threadSync]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      stop();
    };
  }, [stop]);

  const setMuted = useCallback((muted: boolean) => {
    mutedRef.current = muted;
    const room = roomRef.current;
    if (room) {
      void room.localParticipant.setMicrophoneEnabled(!muted, MIC_CAPTURE_OPTIONS).catch(() => {});
    }
  }, []);

  const interrupt = useCallback(() => {
    clearPlayoutTailTimer();
    sendDataJson({ type: 'interrupt' });
    aiActiveRef.current = false;
  }, [clearPlayoutTailTimer, sendDataJson]);

  const start = useCallback(async (
    params: LiveKitVoiceStartParams,
    signal?: AbortSignal,
  ): Promise<VoiceTransportStartResult> => {
    stop();
    mutedRef.current = false;
    activeTurnIdRef.current = undefined;
    const seq = ++startSeqRef.current;
    const isStale = () => !mountedRef.current || seq !== startSeqRef.current || Boolean(signal?.aborted);

    dispatch({ type: 'RESET_CAPTIONS' });
    threadIdRef.current = params.threadId;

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
      }, signal);
    } catch (err) {
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      const message = err instanceof Error ? err.message : '无法建立 LiveKit WebRTC 会话';
      return { ok: false, message };
    }

    if (isStale()) {
      return { ok: false, message: '通话已取消' };
    }

    let livekit: typeof import('livekit-client');
    try {
      livekit = await import('livekit-client');
    } catch (err) {
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      const message = err instanceof Error ? err.message : '加载 LiveKit SDK 失败';
      return { ok: false, message };
    }

    if (isStale()) {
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
        room.removeAllListeners();
        void room.disconnect().catch(() => {});
      }
    };

    room.on(
      RoomEvent.TrackSubscribed,
      (track: RemoteTrack) => {
        if (roomRef.current !== room || !mountedRef.current) return;
        if (track.kind !== Track.Kind.Audio) return;
        detachRemoteAudio();
        remoteTrackRef.current = track;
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
        detachRemoteAudio();
        clearPlayoutTailTimer();
        aiActiveRef.current = false;
        dispatch({ type: 'SET_AI_PLAYING', playing: false });
      }
    });

    room.on(RoomEvent.DataReceived, (payload: Uint8Array) => {
      if (roomRef.current !== room || !mountedRef.current) return;
      const event = decodeVoiceDataChannelEvent(payload);
      if (!event) return;

      const activeThreadId = threadIdRef.current;
      const turnId = 'turn_id' in event ? event.turn_id : undefined;
      const isStaleTurn = Boolean(turnId && activeTurnIdRef.current && turnId !== activeTurnIdRef.current);

      switch (event.type) {
        case 'turn_start': {
          const resolvedTurnId = turnId ?? `livekit-turn-${Date.now()}`;
          activeTurnIdRef.current = resolvedTurnId;
          clearPlayoutTailTimer();
          dispatch({ type: 'SET_ASSISTANT_CAPTION', text: '' });
          dispatch({ type: 'SET_AI_STREAMING', streaming: true });
          aiActiveRef.current = true;
          if (activeThreadId) {
            threadSync.dispatchEvent(activeThreadId, {
              event: 'run_start',
              data: { run_id: resolvedTurnId, thread_id: activeThreadId },
            });
          }
          break;
        }
        case 'vad_state': {
          if (!mutedRef.current) {
            dispatch({ type: 'SET_USER_SPEAKING', speaking: event.speaking });
            if (event.speaking) {
              dispatch({ type: 'SET_TRANSCRIPT', text: '' });
            }
          }
          break;
        }
        case 'transcript_partial': {
          dispatch({ type: 'SET_TRANSCRIPT', text: event.text });
          break;
        }
        case 'transcript': {
          if (isStaleTurn) break;
          dispatch({ type: 'SET_TRANSCRIPT', text: event.text });
          if (activeThreadId) {
            threadSync.pushUserMessage(activeThreadId, event.text);
          }
          break;
        }
        case 'token': {
          if (isStaleTurn) break;
          clearPlayoutTailTimer();
          dispatch({ type: 'APPEND_ASSISTANT_CAPTION', chunk: event.content });
          dispatch({ type: 'SET_AI_PLAYING', playing: true });
          aiActiveRef.current = true;
          if (activeThreadId) {
            const runId = turnId ?? activeTurnIdRef.current ?? `livekit-turn-${Date.now()}`;
            if (!activeTurnIdRef.current) {
              activeTurnIdRef.current = runId;
            }
            const messageId = event.message_id ?? `livekit-msg-${runId}`;
            threadSync.dispatchEvent(activeThreadId, {
              event: 'token',
              data: { run_id: runId, message_id: messageId, content: event.content },
            });
          }
          break;
        }
        case 'audio_abort':
          if (isStaleTurn) break;
          activeTurnIdRef.current = undefined;
          clearPlayoutTailTimer();
          aiActiveRef.current = false;
          dispatch({ type: 'INTERRUPT' });
          threadSync.markCancelled(activeThreadId);
          break;
        case 'done': {
          if (isStaleTurn) break;
          const completedRunId = turnId ?? activeTurnIdRef.current;
          activeTurnIdRef.current = undefined;
          dispatch({ type: 'SET_AI_STREAMING', streaming: false });
          clearPlayoutTailTimer();
          // 服务端发送 done 时音频帧刚推入 LiveKit 队列，延迟释放 isPlaying 以覆盖客户端缓冲播完尾音。
          if (aiActiveRef.current) {
            playoutTailTimerRef.current = setTimeout(() => {
              playoutTailTimerRef.current = null;
              if (roomRef.current !== room || !mountedRef.current) return;
              aiActiveRef.current = false;
              dispatch({ type: 'SET_AI_PLAYING', playing: false });
            }, PLAYOUT_TAIL_MS);
          } else {
            dispatch({ type: 'SET_AI_PLAYING', playing: false });
          }
          if (activeThreadId && completedRunId) {
            threadSync.dispatchEvent(activeThreadId, {
              event: 'done',
              data: { run_id: completedRunId, status: 'completed' },
            });
          } else {
            threadSync.markCancelled(activeThreadId);
          }
          threadSync.invalidateThreadAll(activeThreadId);
          break;
        }
        case 'error': {
          if (event.message) {
            dispatch({ type: 'SET_ERROR', error: event.message });
          }
          activeTurnIdRef.current = undefined;
          clearPlayoutTailTimer();
          aiActiveRef.current = false;
          dispatch({ type: 'INTERRUPT' });
          threadSync.markCancelled(activeThreadId);
          if (event.code === 'SESSION_REVOKED') {
            stop();
            dispatch({ type: 'HANG_UP' });
            notifyUnauthorized();
          }
          break;
        }
        case 'session_ready':
        case 'pong':
          break;
      }
    });

    room.on(RoomEvent.Disconnected, () => {
      if (roomRef.current === room) {
        stop();
        if (mountedRef.current) {
          dispatch({ type: 'HANG_UP' });
        }
      }
    });

    try {
      await room.connect(session.url, session.token);
      if (isStale()) {
        cleanupStaleRoom();
        return { ok: false, message: '通话已取消' };
      }

      await room.localParticipant.setMicrophoneEnabled(
        !mutedRef.current,
        MIC_CAPTURE_OPTIONS,
      );
      if (isStale()) {
        cleanupStaleRoom();
        return { ok: false, message: '通话已取消' };
      }

      dispatch({ type: 'SET_CONNECTION_PHASE', connectionPhase: 'active' });
      return { ok: true };
    } catch (err) {
      cleanupStaleRoom();
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      const message = err instanceof Error ? err.message : '连接 LiveKit 语音房间失败';
      return { ok: false, message };
    }
  }, [clearPlayoutTailTimer, detachRemoteAudio, dispatch, stop, threadSync]);

  return useMemo(() => ({
    start,
    stop,
    setMuted,
    interrupt,
  }), [interrupt, setMuted, start, stop]);
}
