// 实时语音通话统一控制器 Hook：
// 编排传输通道选择（auto -> webrtc -> ws/sse）、静音与打断动作、配置变更/会话切换自动挂断，
// 并结合 voiceCallReducer 统一对外提供通话视图状态与动作接口。

import { useCallback, useEffect, useMemo, useReducer, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import type { ModelSelections } from '@/protocol/api';
import {
  evaluateVoiceBargeIn,
  isVoiceSelectionError,
  useVoiceConfiguration,
  voiceConfigurationKey,
} from './api';
import {
  matchesVoiceSelection,
  normalizeVoiceSpeed,
  normalizeVoiceTransportMode,
  resolveVoiceSelection,
  useVoicePreferences,
  voicePlaybackTarget,
  type VoiceSelection,
} from './preferences';
import { useLiveKitVoiceCall } from './useLiveKitVoiceCall';
import { useVoiceChatStream } from './useVoiceChatStream';
import { useVoiceSession, type VoiceCallPhase } from './useVoiceSession';
import {
  deriveVoiceCallPhase,
  initialVoiceCallState,
  voiceCallReducer,
  type ActiveVoiceTransport,
  type VoiceCallState,
} from './voiceCallReducer';

export interface UseVoiceCallControllerOptions {
  accountId: number;
  threadId?: string;
  kbIds: string[];
  models: ModelSelections;
  onEnsureThread: () => Promise<string>;
  onOpenSettings: () => void;
}

export interface UseVoiceCallControllerResult {
  state: VoiceCallState;
  connectionPhase: VoiceCallPhase;
  isActive: boolean;
  voiceLabel: string;
  transportLabel: string;
  speed: number;
  start: () => Promise<void>;
  stop: (message?: string) => void;
  toggleMute: () => void;
  interrupt: () => void;
}

const VOICE_SETTINGS_CHANGED = '语音设置已变化，请检查模型和音色，再开启语音通话';

function createLinkedAbortController(...signals: Array<AbortSignal | undefined>) {
  const controller = new AbortController();
  const cleanups: Array<() => void> = [];
  for (const signal of signals) {
    if (!signal) continue;
    if (signal.aborted) {
      controller.abort();
      break;
    }
    const onAbort = () => controller.abort();
    signal.addEventListener('abort', onAbort, { once: true });
    cleanups.push(() => signal.removeEventListener('abort', onAbort));
  }
  return {
    signal: controller.signal,
    dispose: () => {
      for (const cleanup of cleanups) cleanup();
    },
  };
}

export function useVoiceCallController({
  accountId,
  threadId,
  kbIds,
  models,
  onEnsureThread,
  onOpenSettings,
}: UseVoiceCallControllerOptions): UseVoiceCallControllerResult {
  const [controlState, dispatch] = useReducer(voiceCallReducer, initialVoiceCallState);
  const mutedRef = useRef(false);
  const activeSelectionRef = useRef<VoiceSelection | null>(null);
  const callSessionAbortRef = useRef<AbortController | null>(null);
  const callThreadIdRef = useRef<string | undefined>(threadId);
  const prevThreadIdRef = useRef<string | undefined>(threadId);

  const queryClient = useQueryClient();
  const config = useVoiceConfiguration(accountId);
  const savedSelection = useVoicePreferences((state) => state.byAccount[accountId]);
  const { asrId, voiceId, speed: resolvedSpeed, transportMode: resolvedTransport } = resolveVoiceSelection(
    config.data,
    savedSelection,
  );
  const speed = normalizeVoiceSpeed(resolvedSpeed);
  const transportMode = normalizeVoiceTransportMode(resolvedTransport);

  const voiceChatStream = useVoiceChatStream();
  const {
    isStreaming,
    isPlaying,
    lastTranscript,
    assistantCaption,
    assistantCaptionRef,
    error: streamError,
    unlock,
    setVolume,
    resetCaptions,
    sendVoiceTurn,
    interrupt: interruptWsStream,
  } = voiceChatStream;

  const {
    phase: liveKitPhase,
    speaking: liveKitSpeaking,
    isStreaming: liveKitIsStreaming,
    isPlaying: liveKitIsPlaying,
    lastTranscript: liveKitLastTranscript,
    assistantCaption: liveKitAssistantCaption,
    error: liveKitError,
    start: startLiveKitCall,
    stop: stopLiveKitCall,
    setMuted: setLiveKitMuted,
    interrupt: interruptLiveKitCall,
    resetCaptions: resetLiveKitCaptions,
  } = useLiveKitVoiceCall();

  useEffect(() => {
    if (threadId) callThreadIdRef.current = threadId;
  }, [threadId]);

  useEffect(() => () => {
    callSessionAbortRef.current?.abort();
    callSessionAbortRef.current = null;
  }, []);

  const voiceLabel = useMemo(() => {
    if (!voiceId || !config.data) return '默认音色';
    const sys = config.data.system_voices.find((item) => item.id === voiceId);
    if (sys) return sys.label;
    const custom = config.data.voices.find((item) => item.id === voiceId);
    return custom?.name ?? '默认音色';
  }, [config.data, voiceId]);

  const selectionIsCurrent = useCallback(
    (selection: VoiceSelection) =>
      matchesVoiceSelection(
        selection,
        resolveVoiceSelection(
          queryClient.getQueryData(voiceConfigurationKey(accountId)),
          useVoicePreferences.getState().byAccount[accountId],
        ),
      ),
    [accountId, queryClient],
  );

  const resolveThreadId = useCallback(async () => {
    if (callThreadIdRef.current) return callThreadIdRef.current;
    const created = await onEnsureThread();
    callThreadIdRef.current = created;
    return created;
  }, [onEnsureThread]);

  const dispatchVoiceTurn = useCallback(
    async (input: { audio?: Blob; text?: string }, signal?: AbortSignal) => {
      const linked = createLinkedAbortController(callSessionAbortRef.current?.signal, signal);
      try {
        if (linked.signal.aborted || !asrId || !voiceId) return;
        const target = voicePlaybackTarget(
          queryClient.getQueryData(voiceConfigurationKey(accountId)),
          voiceId,
        );
        if (!target) {
          dispatch({ type: 'SET_ERROR', error: VOICE_SETTINGS_CHANGED });
          return;
        }
        const activeThreadId = await resolveThreadId();
        if (linked.signal.aborted) return;
        await sendVoiceTurn(
          {
            threadId: activeThreadId,
            audio: input.audio,
            text: input.text,
            asrModelId: asrId,
            voiceId: target.voice_id,
            systemModelId: target.system_model_id,
            speed,
            kbIds,
            models,
          },
          linked.signal,
        );
      } catch (err) {
        if (linked.signal.aborted) return;
        if (isVoiceSelectionError(err)) {
          dispatch({ type: 'SET_ERROR', error: VOICE_SETTINGS_CHANGED });
          void queryClient.invalidateQueries({ queryKey: voiceConfigurationKey(accountId) });
        }
      } finally {
        linked.dispose();
      }
    },
    [accountId, asrId, kbIds, models, queryClient, resolveThreadId, sendVoiceTurn, speed, voiceId],
  );

  const handleNormalUtterance = useCallback(
    async (wav: Blob, signal: AbortSignal) => {
      await dispatchVoiceTurn({ audio: wav }, signal);
    },
    [dispatchVoiceTurn],
  );

  const handleBargeInCheck = useCallback(
    async (wav: Blob, signal: AbortSignal) => {
      if (!asrId) return { action: 'ignore' as const, text: '', reason: 'no_asr' };
      return evaluateVoiceBargeIn(asrId, wav, assistantCaptionRef.current, models, signal);
    },
    [asrId, assistantCaptionRef, models],
  );

  const handleBargeInConfirmed = useCallback(
    (text: string) => {
      const sessionSignal = callSessionAbortRef.current?.signal;
      if (sessionSignal?.aborted) return;
      // 语义确认有效打断：立刻中止旧流并直接携带已转写文本进入新轮次（零二次 ASR）
      interruptWsStream();
      void dispatchVoiceTurn({ text }, sessionSignal);
    },
    [dispatchVoiceTurn, interruptWsStream],
  );

  const {
    phase: wsPhase,
    speaking: wsSpeaking,
    checkingBargeIn,
    bargeInHint,
    error: sessionError,
    start: startWsSession,
    stop: stopWsSession,
  } = useVoiceSession({
    muted: controlState.muted,
    aiActive: isStreaming || isPlaying,
    onNormalUtterance: handleNormalUtterance,
    onBargeInCheck: handleBargeInCheck,
    onBargeInConfirmed: handleBargeInConfirmed,
    onVolumeChange: setVolume,
  });

  const stop = useCallback(
    (message?: string) => {
      activeSelectionRef.current = null;
      callSessionAbortRef.current?.abort();
      callSessionAbortRef.current = null;
      mutedRef.current = false;
      stopWsSession();
      interruptWsStream();
      stopLiveKitCall();
      dispatch({ type: 'HANG_UP', error: message });
    },
    [interruptWsStream, stopLiveKitCall, stopWsSession],
  );

  const toggleMute = useCallback(() => {
    const next = !mutedRef.current;
    mutedRef.current = next;
    dispatch({ type: 'SET_MUTED', muted: next });
    if (controlState.transport === 'webrtc') {
      setLiveKitMuted(next);
    }
  }, [controlState.transport, setLiveKitMuted]);

  const interrupt = useCallback(() => {
    dispatch({ type: 'INTERRUPT' });
    if (controlState.transport === 'webrtc') {
      interruptLiveKitCall();
    } else {
      interruptWsStream();
    }
  }, [controlState.transport, interruptLiveKitCall, interruptWsStream]);

  // 从一个已有会话切换到另一个会话时自动挂断通话；草稿态首次发声建会话时保持连续通话
  useEffect(() => {
    const prev = prevThreadIdRef.current;
    prevThreadIdRef.current = threadId;
    if (prev !== undefined && prev !== threadId) {
      let cancelled = false;
      queueMicrotask(() => {
        if (!cancelled) stop();
      });
      return () => {
        cancelled = true;
      };
    }
    return undefined;
  }, [stop, threadId]);

  const activeTransport: ActiveVoiceTransport = controlState.transport;
  const isWebRtc = activeTransport === 'webrtc';
  const connectionPhase: VoiceCallPhase = isWebRtc ? liveKitPhase : wsPhase;

  useEffect(() => {
    const expected = activeSelectionRef.current;
    if (connectionPhase === 'off' || !expected || matchesVoiceSelection(expected, { asrId, voiceId })) {
      return;
    }
    let cancelled = false;
    queueMicrotask(() => {
      if (cancelled || activeSelectionRef.current !== expected || selectionIsCurrent(expected)) return;
      stop(VOICE_SETTINGS_CHANGED);
    });
    return () => {
      cancelled = true;
    };
  }, [asrId, connectionPhase, selectionIsCurrent, stop, voiceId]);

  const start = useCallback(async () => {
    if (!asrId || !voiceId) {
      stop();
      onOpenSettings();
      return;
    }
    const selection = { asrId, voiceId };
    if (!selectionIsCurrent(selection)) {
      stop();
      onOpenSettings();
      return;
    }
    const target = voicePlaybackTarget(
      queryClient.getQueryData(voiceConfigurationKey(accountId)),
      voiceId,
    );
    if (!target) {
      stop();
      onOpenSettings();
      return;
    }

    callSessionAbortRef.current?.abort();
    const callAbort = new AbortController();
    callSessionAbortRef.current = callAbort;
    activeSelectionRef.current = selection;
    callThreadIdRef.current = threadId;
    mutedRef.current = false;
    resetCaptions();
    resetLiveKitCaptions();
    if (transportMode !== 'webrtc') {
      unlock();
    }

    const isCurrent = () => activeSelectionRef.current === selection && selectionIsCurrent(selection);

    if (transportMode !== 'ws') {
      try {
        const activeThreadId = await resolveThreadId();
        if (callAbort.signal.aborted || !isCurrent()) return;
        dispatch({ type: 'START_CONNECTING', transport: 'webrtc' });
        const result = await startLiveKitCall(
          {
            threadId: activeThreadId,
            asrModelId: asrId,
            voiceId: target.voice_id,
            systemModelId: target.system_model_id,
            speed,
            kbIds,
            models,
          },
          callAbort.signal,
        );
        if (result.ok) {
          dispatch({ type: 'SET_CONNECTION_PHASE', connectionPhase: 'active' });
          return;
        }
        if (transportMode === 'webrtc') {
          dispatch({ type: 'HANG_UP' });
          toast.error(result.message);
          return;
        }
        // auto 模式下 WebRTC 不可用，无缝回退至经典语音通道
      } catch (err) {
        if (callAbort.signal.aborted) return;
        if (transportMode === 'webrtc') {
          const message = err instanceof Error ? err.message : '连接 LiveKit WebRTC 失败';
          dispatch({ type: 'HANG_UP' });
          toast.error(message);
          return;
        }
      }
    }

    if (callAbort.signal.aborted || !isCurrent()) return;
    dispatch({ type: 'START_CONNECTING', transport: 'ws' });
    unlock();
    void startWsSession(isCurrent);
  }, [
    accountId,
    asrId,
    kbIds,
    models,
    onOpenSettings,
    queryClient,
    resetCaptions,
    resetLiveKitCaptions,
    resolveThreadId,
    selectionIsCurrent,
    speed,
    startLiveKitCall,
    startWsSession,
    stop,
    threadId,
    transportMode,
    unlock,
    voiceId,
  ]);

  const userSpeaking = isWebRtc ? (controlState.muted ? false : liveKitSpeaking) : wsSpeaking;
  const aiStreaming = isWebRtc ? liveKitIsStreaming : isStreaming;
  const aiPlaying = isWebRtc ? liveKitIsPlaying : isPlaying;
  const effectiveCheckingBargeIn = isWebRtc ? false : checkingBargeIn;
  const combinedError =
    controlState.error ?? (isWebRtc ? liveKitError : (sessionError ?? streamError));

  const state: VoiceCallState = useMemo(
    () => ({
      connectionPhase,
      phase: deriveVoiceCallPhase({
        connectionPhase,
        muted: controlState.muted,
        checkingBargeIn: effectiveCheckingBargeIn,
        aiPlaying,
        aiStreaming,
      }),
      transport: activeTransport,
      muted: controlState.muted,
      userSpeaking,
      aiStreaming,
      aiPlaying,
      checkingBargeIn: effectiveCheckingBargeIn,
      bargeInHint: isWebRtc ? undefined : bargeInHint,
      lastTranscript: isWebRtc ? liveKitLastTranscript : lastTranscript,
      assistantCaption: isWebRtc ? liveKitAssistantCaption : assistantCaption,
      error: combinedError,
    }),
    [
      activeTransport,
      aiPlaying,
      aiStreaming,
      assistantCaption,
      bargeInHint,
      combinedError,
      connectionPhase,
      controlState.muted,
      effectiveCheckingBargeIn,
      isWebRtc,
      lastTranscript,
      liveKitAssistantCaption,
      liveKitLastTranscript,
      userSpeaking,
    ],
  );

  return {
    state,
    connectionPhase,
    isActive: connectionPhase !== 'off',
    voiceLabel,
    transportLabel: isWebRtc ? 'WebRTC' : '经典通道',
    speed,
    start,
    stop,
    toggleMute,
    interrupt,
  };
}
