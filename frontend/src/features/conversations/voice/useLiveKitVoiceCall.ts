// LiveKit WebRTC 实时语音通话 Hook：
// 通过自托管 LiveKit SFU 建立全双工 Opus 音频通道与可靠 DataChannel 信令，
// 复用浏览器原生 WebRTC AEC/NS/AGC，由服务端 Silero VAD + Two-Pass ASR 统一驱动实时预览字幕与句尾高精度精修，
// 通过 VoiceTurnGate 屏蔽打断后的旧轮次残帧，并将全部状态事件直接派发至统一的 voiceCallReducer。

import { useCallback, useEffect, useMemo, useRef, type Dispatch } from 'react';
import type { RemoteTrack, Room } from 'livekit-client';
import { decodeVoiceDataChannelEvent } from '@/protocol/voice';
import { notifyUnauthorized } from '@/shared/api/token';
import { useThreadSyncFacade } from '../runtime/threadSyncFacade';
import { createVoiceWebRtcSession } from './api';
import type { VoiceTransportStartParams, VoiceTransportStartResult } from './transportAdapter';
import type { VoiceCallAction } from './voiceCallReducer';
import { VoiceTurnGate } from './voiceTurnGate';

export type LiveKitVoiceStartParams = VoiceTransportStartParams;

export interface UseLiveKitVoiceCallOptions {
  onDisconnected?: () => void;
}

const PLAYOUT_TAIL_MS = 350;

const MIC_CAPTURE_OPTIONS = {
  echoCancellation: true,
  noiseSuppression: true,
  autoGainControl: true,
} as const;

const textEncoder = new TextEncoder();

export function useLiveKitVoiceCall(
  dispatch: Dispatch<VoiceCallAction>,
  options?: UseLiveKitVoiceCallOptions,
) {
  const threadSync = useThreadSyncFacade();

  const roomRef = useRef<Room | null>(null);
  const threadIdRef = useRef<string | undefined>(undefined);
  const turnGateRef = useRef<VoiceTurnGate>(new VoiceTurnGate());
  const prevUserSpeakingRef = useRef(false);
  const mutedRef = useRef(false);
  const aiActiveRef = useRef(false);
  const remoteTrackRef = useRef<RemoteTrack | null>(null);
  const remoteAudioElRef = useRef<HTMLAudioElement | null>(null);
  const playoutTailTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const startSeqRef = useRef(0);
  const mountedRef = useRef(true);
  const onDisconnectedRef = useRef<(() => void) | undefined>(options?.onDisconnected);

  useEffect(() => {
    onDisconnectedRef.current = options?.onDisconnected;
  }, [options?.onDisconnected]);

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
    prevUserSpeakingRef.current = false;
    turnGateRef.current.reset();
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
    if (muted) {
      prevUserSpeakingRef.current = false;
    }
    const room = roomRef.current;
    if (room) {
      void room.localParticipant.setMicrophoneEnabled(!muted, MIC_CAPTURE_OPTIONS).catch(() => {});
    }
  }, []);

  const interrupt = useCallback(() => {
    clearPlayoutTailTimer();
    turnGateRef.current.interrupt();
    sendDataJson({ type: 'interrupt' });
    aiActiveRef.current = false;
  }, [clearPlayoutTailTimer, sendDataJson]);

  const start = useCallback(async (
    params: LiveKitVoiceStartParams,
    signal?: AbortSignal,
  ): Promise<VoiceTransportStartResult> => {
    stop();
    mutedRef.current = false;
    prevUserSpeakingRef.current = false;
    turnGateRef.current.reset();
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
        element.muted = false;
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
      const turnGate = turnGateRef.current;

      switch (event.type) {
        case 'session_ready': {
          if (event.thread_id && !threadIdRef.current) {
            threadIdRef.current = event.thread_id;
          }
          break;
        }
        case 'vad_state': {
          if (mutedRef.current) {
            prevUserSpeakingRef.current = false;
            break;
          }
          const wasSpeaking = prevUserSpeakingRef.current;
          prevUserSpeakingRef.current = event.speaking;
          dispatch({ type: 'SET_USER_SPEAKING', speaking: event.speaking });
          // 仅在 false -> true 上升沿清空上一轮字幕，避免持续说话期间每 100ms 误清空实时字幕
          if (!wasSpeaking && event.speaking) {
            dispatch({ type: 'SET_TRANSCRIPT', text: '' });
          }
          break;
        }
        case 'transcript_partial': {
          dispatch({ type: 'SET_TRANSCRIPT', text: event.text });
          break;
        }
        case 'transcript_final': {
          dispatch({ type: 'SET_TRANSCRIPT', text: event.text });
          if (activeThreadId) {
            threadSync.pushUserMessage(activeThreadId, event.text);
          }
          break;
        }
        case 'turn_start': {
          const resolvedTurnId =
            turnGate.onTurnStart(event.turn_id ?? `livekit-turn-${Date.now()}`) ??
            `livekit-turn-${Date.now()}`;
          clearPlayoutTailTimer();
          if (remoteAudioElRef.current) {
            remoteAudioElRef.current.muted = false;
          }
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
        case 'assistant_token': {
          if (!turnGate.shouldAccept('assistant_token', event.turn_id)) break;
          clearPlayoutTailTimer();
          if (remoteAudioElRef.current) {
            remoteAudioElRef.current.muted = false;
          }
          dispatch({ type: 'APPEND_ASSISTANT_CAPTION', chunk: event.content });
          dispatch({ type: 'SET_AI_PLAYING', playing: true });
          aiActiveRef.current = true;
          if (activeThreadId) {
            const runId =
              event.turn_id ?? turnGate.getCurrentTurnId() ?? `livekit-turn-${Date.now()}`;
            if (!turnGate.getCurrentTurnId()) {
              turnGate.onTurnStart(runId);
            }
            const messageId = event.message_id ?? `livekit-msg-${runId}`;
            threadSync.dispatchEvent(activeThreadId, {
              event: 'token',
              data: { run_id: runId, message_id: messageId, content: event.content },
            });
          }
          break;
        }
        case 'soft_pause': {
          if (!turnGate.shouldAccept('soft_pause', event.turn_id)) break;
          if (remoteAudioElRef.current) {
            remoteAudioElRef.current.muted = true;
          }
          dispatch({ type: 'SOFT_PAUSE', hint: event.reason });
          break;
        }
        case 'resume_playback': {
          if (!turnGate.shouldAccept('resume_playback', event.turn_id)) break;
          if (remoteAudioElRef.current) {
            remoteAudioElRef.current.muted = false;
          }
          dispatch({ type: 'RESUME_PLAYBACK' });
          break;
        }
        case 'hard_cancel': {
          if (!turnGate.hardCancel(event.turn_id)) break;
          clearPlayoutTailTimer();
          aiActiveRef.current = false;
          dispatch({ type: 'INTERRUPT' });
          threadSync.markCancelled(activeThreadId);
          break;
        }
        case 'turn_done': {
          const doneResult = turnGate.onDone(event.turn_id);
          if (!doneResult.accepted) break;
          const completedRunId = doneResult.completedTurnId;
          dispatch({ type: 'SET_AI_STREAMING', streaming: false });
          clearPlayoutTailTimer();
          // 服务端发送 turn_done 时音频帧刚推入 LiveKit 队列，延迟释放 isPlaying 以覆盖客户端缓冲播完尾音。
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
          turnGate.interrupt(event.turn_id);
          clearPlayoutTailTimer();
          aiActiveRef.current = false;
          dispatch({ type: 'INTERRUPT' });
          threadSync.markCancelled(activeThreadId);
          if (event.code === 'SESSION_REVOKED') {
            stop();
            dispatch({ type: 'HANG_UP' });
            onDisconnectedRef.current?.();
            notifyUnauthorized();
          }
          break;
        }
      }
    });

    room.on(RoomEvent.Reconnecting, () => {
      if (roomRef.current !== room || !mountedRef.current) return;
      clearPlayoutTailTimer();
      prevUserSpeakingRef.current = false;
      aiActiveRef.current = false;
      turnGateRef.current.reset();
      dispatch({ type: 'RECONNECTING' });
    });

    room.on(RoomEvent.Reconnected, () => {
      if (roomRef.current !== room || !mountedRef.current) return;
      dispatch({ type: 'RECONNECTED' });
      void room.localParticipant
        .setMicrophoneEnabled(!mutedRef.current, MIC_CAPTURE_OPTIONS)
        .catch(() => {});
    });

    room.on(RoomEvent.Disconnected, () => {
      if (roomRef.current === room) {
        stop();
        if (mountedRef.current) {
          dispatch({ type: 'HANG_UP' });
          onDisconnectedRef.current?.();
        }
      }
    });

    try {
      const livekitUrl = (session.url || session.livekit_url || '').trim();
      if (!livekitUrl) {
        throw new Error('服务端未返回 LiveKit 连接地址');
      }
      await room.connect(livekitUrl, session.token);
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
