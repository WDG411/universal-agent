// LiveKit WebRTC 实时语音通话 Hook（与 Android LiveKitVoiceTransport 对齐）：
// - 禁用 Opus DTX + 启用 RED + AudioPresets.speech，保障服务端 Silero VAD v5 与 280ms 预滚连续性；
// - 建连开麦后严格等待服务端 session_ready（超过 8s 未就绪则报错并挂断，绝不伪装已连接）；
// - 接入 ActiveSpeakersChanged / ConnectionQualityChanged / AudioPlaybackStatusChanged + room.startAudio()；
// - 统一远端音量控制（说话期 0.2 Ducking + soft_pause 静音 + 全路径防静音泄漏）与通话中 session_start 热更新。

import { useCallback, useEffect, useMemo, useRef, type Dispatch } from 'react';
import type { ConnectionQuality, Participant, RemoteTrack, Room } from 'livekit-client';
import { decodeVoiceDataChannelEvent } from '@/protocol/voice';
import { useThreadSyncFacade } from '../runtime/threadSyncFacade';
import { createVoiceWebRtcSession } from './api';
import { handleVoiceDataChannelEvent } from './liveKitDataHandler';
import type {
  VoiceSessionConfigUpdate,
  VoiceTransportStartParams,
  VoiceTransportStartResult,
} from './transportAdapter';
import type { VoiceCallAction, VoiceConnectionQuality } from './voiceCallReducer';
import { VoiceTurnGate } from './voiceTurnGate';

export type LiveKitVoiceStartParams = VoiceTransportStartParams;

export interface UseLiveKitVoiceCallOptions {
  onDisconnected?: () => void;
}

const PLAYOUT_TAIL_MS = 350;
const SESSION_READY_TIMEOUT_MS = 8000;
const SESSION_START_RETRY_INTERVAL_MS = 1500;
const DUCKING_VOLUME = 0.2;
const FULL_VOLUME = 1.0;

const MIC_CAPTURE_OPTIONS = {
  channelCount: 1,
  echoCancellation: true,
  noiseSuppression: true,
  autoGainControl: true,
} as const;

const textEncoder = new TextEncoder();

function mapConnectionQuality(quality: ConnectionQuality): VoiceConnectionQuality {
  switch (String(quality)) {
    case 'excellent':
      return 'excellent';
    case 'good':
      return 'good';
    case 'poor':
      return 'poor';
    case 'lost':
      return 'lost';
    default:
      return 'unknown';
  }
}

export function useLiveKitVoiceCall(
  dispatch: Dispatch<VoiceCallAction>,
  options?: UseLiveKitVoiceCallOptions,
) {
  const threadSync = useThreadSyncFacade();

  const roomRef = useRef<Room | null>(null);
  const threadIdRef = useRef<string | undefined>(undefined);
  const turnGateRef = useRef<VoiceTurnGate>(new VoiceTurnGate());
  const prevUserSpeakingRef = useRef(false);
  const userSpeakingRef = useRef(false);
  const mutedRef = useRef(false);
  const aiActiveRef = useRef(false);
  const remoteSpeakingRef = useRef(false);
  const softPausedRef = useRef(false);
  const sessionReadyRef = useRef(false);
  const remoteAudioVolumeRef = useRef(FULL_VOLUME);
  const remoteTrackRef = useRef<RemoteTrack | null>(null);
  const remoteAudioElRef = useRef<HTMLAudioElement | null>(null);
  const playoutTailTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const sessionReadyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const sessionStartRetryTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const muteChainRef = useRef<Promise<void>>(Promise.resolve());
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

  const clearSessionReadyTimer = useCallback(() => {
    if (sessionReadyTimerRef.current !== null) {
      clearTimeout(sessionReadyTimerRef.current);
      sessionReadyTimerRef.current = null;
    }
    if (sessionStartRetryTimerRef.current !== null) {
      clearInterval(sessionStartRetryTimerRef.current);
      sessionStartRetryTimerRef.current = null;
    }
  }, []);

  const applyRemoteAudioVolume = useCallback((volume: number) => {
    const clamped = Math.max(0, Math.min(1, volume));
    remoteAudioVolumeRef.current = clamped;
    const el = remoteAudioElRef.current;
    if (!el) return;
    el.muted = clamped <= 0.001;
    el.volume = clamped;
  }, []);

  const syncRemoteAudioVolume = useCallback(() => {
    if (softPausedRef.current) {
      applyRemoteAudioVolume(0);
    } else if (aiActiveRef.current && !mutedRef.current && userSpeakingRef.current) {
      applyRemoteAudioVolume(DUCKING_VOLUME);
    } else {
      applyRemoteAudioVolume(FULL_VOLUME);
    }
  }, [applyRemoteAudioVolume]);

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
    const room = roomRef.current;
    if (room) {
      try {
        const encoded = textEncoder.encode(JSON.stringify({ type: 'interrupt' }));
        void room.localParticipant.publishData(encoded, { reliable: true });
      } catch {
        // 忽略断开前发送打断异常
      }
    }
    mutedRef.current = false;
    prevUserSpeakingRef.current = false;
    userSpeakingRef.current = false;
    aiActiveRef.current = false;
    remoteSpeakingRef.current = false;
    softPausedRef.current = false;
    sessionReadyRef.current = false;
    remoteAudioVolumeRef.current = FULL_VOLUME;
    turnGateRef.current.reset();
    clearPlayoutTailTimer();
    clearSessionReadyTimer();
    detachRemoteAudio();
    roomRef.current = null;
    if (room) {
      room.removeAllListeners();
      void room.disconnect().catch(() => {});
    }
    threadSync.markCancelled(threadIdRef.current);
  }, [clearPlayoutTailTimer, clearSessionReadyTimer, detachRemoteAudio, threadSync]);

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
      userSpeakingRef.current = false;
      softPausedRef.current = false;
      applyRemoteAudioVolume(FULL_VOLUME);
    } else {
      syncRemoteAudioVolume();
    }
    const room = roomRef.current;
    if (!room) return;
    muteChainRef.current = muteChainRef.current
      .catch(() => {})
      .then(async () => {
        if (roomRef.current !== room || !mountedRef.current) return;
        await room.localParticipant.setMicrophoneEnabled(!mutedRef.current, MIC_CAPTURE_OPTIONS);
      })
      .catch(() => {});
  }, [applyRemoteAudioVolume, syncRemoteAudioVolume]);

  const interrupt = useCallback(() => {
    clearPlayoutTailTimer();
    softPausedRef.current = false;
    aiActiveRef.current = false;
    remoteSpeakingRef.current = false;
    userSpeakingRef.current = false;
    prevUserSpeakingRef.current = false;
    applyRemoteAudioVolume(FULL_VOLUME);
    turnGateRef.current.interrupt();
    sendDataJson({ type: 'interrupt' });
  }, [applyRemoteAudioVolume, clearPlayoutTailTimer, sendDataJson]);

  const updateSessionConfig = useCallback((config: VoiceSessionConfigUpdate) => {
    const modelsPayload: Record<string, string> = {};
    for (const [role, modelId] of Object.entries(config.models)) {
      if (typeof modelId === 'string' && modelId) {
        modelsPayload[role] = modelId;
      }
    }
    sendDataJson({
      type: 'session_start',
      thread_id: config.threadId,
      voice_id: config.voiceId ?? null,
      system_model_id: config.systemModelId ?? null,
      speed: config.speed,
      kb_ids: config.kbIds,
      models: modelsPayload,
    });
  }, [sendDataJson]);

  const resumeAudioPlayback = useCallback(async () => {
    const room = roomRef.current;
    if (!room) return;
    try {
      await room.startAudio();
    } catch {
      // 状态由 room.canPlaybackAudio 统一反映
    }
    const el = remoteAudioElRef.current;
    if (el) {
      try {
        await el.play();
      } catch {
        // 忽略播放异常
      }
    }
    if (mountedRef.current && roomRef.current === room) {
      dispatch({ type: 'SET_AUDIO_PLAYBACK_BLOCKED', blocked: !room.canPlaybackAudio });
    }
  }, [dispatch]);

  const start = useCallback(async (
    params: LiveKitVoiceStartParams,
    signal?: AbortSignal,
  ): Promise<VoiceTransportStartResult> => {
    stop();
    mutedRef.current = false;
    prevUserSpeakingRef.current = false;
    userSpeakingRef.current = false;
    aiActiveRef.current = false;
    remoteSpeakingRef.current = false;
    softPausedRef.current = false;
    sessionReadyRef.current = false;
    remoteAudioVolumeRef.current = FULL_VOLUME;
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

    const { AudioPresets, Room: LiveKitRoom, RoomEvent, Track } = livekit;
    const room = new LiveKitRoom({
      adaptiveStream: false,
      dynacast: false,
      audioCaptureDefaults: MIC_CAPTURE_OPTIONS,
      publishDefaults: {
        audioPreset: AudioPresets.speech,
        dtx: false,
        red: true,
      },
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

    const markSessionActive = () => {
      if (roomRef.current !== room || !mountedRef.current) return;
      clearSessionReadyTimer();
      sessionReadyRef.current = true;
      dispatch({ type: 'SET_CONNECTION_PHASE', connectionPhase: 'active' });
    };

    room.on(RoomEvent.TrackSubscribed, (track: RemoteTrack) => {
      if (roomRef.current !== room || !mountedRef.current) return;
      if (track.kind !== Track.Kind.Audio) return;
      detachRemoteAudio();
      remoteTrackRef.current = track;
      const element = track.attach() as HTMLAudioElement;
      element.autoplay = true;
      element.style.display = 'none';
      document.body.appendChild(element);
      remoteAudioElRef.current = element;
      applyRemoteAudioVolume(remoteAudioVolumeRef.current);
      void element.play().catch(() => {
        if (roomRef.current === room && mountedRef.current) {
          dispatch({ type: 'SET_AUDIO_PLAYBACK_BLOCKED', blocked: true });
        }
      });
    });

    room.on(RoomEvent.TrackUnsubscribed, (track: RemoteTrack) => {
      if (roomRef.current !== room || !mountedRef.current) return;
      if (track.kind === Track.Kind.Audio) {
        detachRemoteAudio();
        clearPlayoutTailTimer();
        remoteSpeakingRef.current = false;
        aiActiveRef.current = false;
        softPausedRef.current = false;
        applyRemoteAudioVolume(FULL_VOLUME);
        dispatch({ type: 'SET_AI_PLAYING', playing: false });
      }
    });

    room.on(RoomEvent.AudioPlaybackStatusChanged, () => {
      if (roomRef.current !== room || !mountedRef.current) return;
      dispatch({ type: 'SET_AUDIO_PLAYBACK_BLOCKED', blocked: !room.canPlaybackAudio });
    });

    room.on(RoomEvent.ActiveSpeakersChanged, (speakers: Participant[]) => {
      if (roomRef.current !== room || !mountedRef.current) return;
      const localId = room.localParticipant.identity;
      const nowRemoteSpeaking = speakers.some((participant) => participant.identity !== localId);
      if (nowRemoteSpeaking === remoteSpeakingRef.current) return;
      remoteSpeakingRef.current = nowRemoteSpeaking;
      if (nowRemoteSpeaking) {
        clearPlayoutTailTimer();
        aiActiveRef.current = true;
      }
      dispatch({ type: 'SET_AI_PLAYING', playing: nowRemoteSpeaking });
      if (!nowRemoteSpeaking && !aiActiveRef.current && !softPausedRef.current) {
        applyRemoteAudioVolume(FULL_VOLUME);
      } else {
        syncRemoteAudioVolume();
      }
    });

    room.on(
      RoomEvent.ConnectionQualityChanged,
      (quality: ConnectionQuality, participant: Participant) => {
        if (roomRef.current !== room || !mountedRef.current) return;
        const localId = room.localParticipant.identity;
        const isLocal =
          participant === room.localParticipant ||
          (Boolean(localId) && participant.identity === localId);
        if (isLocal) {
          dispatch({
            type: 'SET_CONNECTION_QUALITY',
            quality: mapConnectionQuality(quality),
          });
        }
      },
    );

    room.on(RoomEvent.DataReceived, (payload: Uint8Array) => {
      if (roomRef.current !== room || !mountedRef.current) return;
      const event = decodeVoiceDataChannelEvent(payload);
      if (!event) return;
      handleVoiceDataChannelEvent(event, {
        dispatch,
        threadSync,
        turnGate: turnGateRef.current,
        getThreadId: () => threadIdRef.current,
        setThreadIdIfEmpty: (tid) => {
          if (!threadIdRef.current) threadIdRef.current = tid;
        },
        isMuted: () => mutedRef.current,
        getPrevUserSpeaking: () => prevUserSpeakingRef.current,
        setUserSpeakingFlags: (speaking) => {
          prevUserSpeakingRef.current = speaking;
          userSpeakingRef.current = speaking;
        },
        setSoftPaused: (paused) => {
          softPausedRef.current = paused;
        },
        isSoftPaused: () => softPausedRef.current,
        setAiActive: (active) => {
          aiActiveRef.current = active;
        },
        isAiOrRemoteActive: () => aiActiveRef.current || remoteSpeakingRef.current,
        clearRemoteSpeaking: () => {
          remoteSpeakingRef.current = false;
        },
        applyFullVolume: () => applyRemoteAudioVolume(FULL_VOLUME),
        applyMutedVolume: () => applyRemoteAudioVolume(0),
        syncVolume: syncRemoteAudioVolume,
        clearPlayoutTailTimer,
        schedulePlayoutTailClear: () => {
          playoutTailTimerRef.current = setTimeout(() => {
            playoutTailTimerRef.current = null;
            if (roomRef.current !== room || !mountedRef.current) return;
            aiActiveRef.current = false;
            remoteSpeakingRef.current = false;
            dispatch({ type: 'SET_AI_PLAYING', playing: false });
          }, PLAYOUT_TAIL_MS);
        },
        markSessionActive,
        handleSessionRevoked: () => {
          stop();
          dispatch({ type: 'HANG_UP' });
          onDisconnectedRef.current?.();
        },
      });
    });

    room.on(RoomEvent.Reconnecting, () => {
      if (roomRef.current !== room || !mountedRef.current) return;
      clearPlayoutTailTimer();
      prevUserSpeakingRef.current = false;
      userSpeakingRef.current = false;
      aiActiveRef.current = false;
      remoteSpeakingRef.current = false;
      softPausedRef.current = false;
      applyRemoteAudioVolume(FULL_VOLUME);
      turnGateRef.current.reset();
      dispatch({ type: 'RECONNECTING' });
    });

    room.on(RoomEvent.Reconnected, () => {
      if (roomRef.current !== room || !mountedRef.current) return;
      applyRemoteAudioVolume(FULL_VOLUME);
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

      // 趁点击按钮的用户手势上下文主动解锁浏览器音频播放上下文
      await room.startAudio().catch(() => {});
      if (mountedRef.current && roomRef.current === room) {
        dispatch({ type: 'SET_AUDIO_PLAYBACK_BLOCKED', blocked: !room.canPlaybackAudio });
      }

      await room.localParticipant.setMicrophoneEnabled(
        !mutedRef.current,
        MIC_CAPTURE_OPTIONS,
      );
      if (isStale()) {
        cleanupStaleRoom();
        return { ok: false, message: '通话已取消' };
      }

      // 建连开麦后主动发送 session_start 同步配置并触发服务端 session_ready，
      // 防止首包 session_ready 在 DataChannel/ICE 切换瞬间丢失导致 8s 超时挂断。
      const sessionStartPayload = {
        type: 'session_start',
        thread_id: params.threadId,
        voice_id: params.voiceId ?? null,
        system_model_id: params.systemModelId ?? null,
        speed: params.speed,
        kb_ids: params.kbIds,
        models: modelsPayload,
      };
      sendDataJson(sessionStartPayload);

      // 等待服务端订阅上行音轨并下发 session_ready 再切入聆听态；未就绪前按 1.5s 间隔重试握手
      if (!sessionReadyRef.current) {
        clearSessionReadyTimer();
        sessionStartRetryTimerRef.current = setInterval(() => {
          if (roomRef.current !== room || !mountedRef.current || sessionReadyRef.current) {
            if (sessionStartRetryTimerRef.current !== null) {
              clearInterval(sessionStartRetryTimerRef.current);
              sessionStartRetryTimerRef.current = null;
            }
            return;
          }
          sendDataJson(sessionStartPayload);
        }, SESSION_START_RETRY_INTERVAL_MS);
        sessionReadyTimerRef.current = setTimeout(() => {
          sessionReadyTimerRef.current = null;
          if (roomRef.current === room && mountedRef.current && !sessionReadyRef.current) {
            stop();
            dispatch({
              type: 'HANG_UP',
              error: '语音媒体服务握手超时（未收到服务端就绪确认），请检查语音服务后重试',
            });
            onDisconnectedRef.current?.();
          }
        }, SESSION_READY_TIMEOUT_MS);
      }
      return { ok: true };
    } catch (err) {
      cleanupStaleRoom();
      if (!mountedRef.current || seq !== startSeqRef.current) {
        return { ok: false, message: '通话已取消' };
      }
      const message = err instanceof Error ? err.message : '连接 LiveKit 语音房间失败';
      return { ok: false, message };
    }
  }, [
    applyRemoteAudioVolume,
    clearPlayoutTailTimer,
    clearSessionReadyTimer,
    detachRemoteAudio,
    dispatch,
    sendDataJson,
    stop,
    syncRemoteAudioVolume,
    threadSync,
  ]);

  return useMemo(() => ({
    start,
    stop,
    setMuted,
    interrupt,
    updateSessionConfig,
    resumeAudioPlayback,
  }), [interrupt, resumeAudioPlayback, setMuted, start, stop, updateSessionConfig]);
}
