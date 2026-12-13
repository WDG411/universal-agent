// 实时语音通话统一控制器 Hook：
// 通过 VoiceTransportAdapter（LiveKitTransportAdapter / ClassicSseTransportAdapter）
// 驱动单一数据源 voiceCallReducer，编排通道自动降级、静音/打断与配置变更自动挂断。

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
import {
  ClassicSseTransportAdapter,
  LiveKitTransportAdapter,
  type VoiceTransportAdapter,
} from './transportAdapter';
import { useLiveKitVoiceCall } from './useLiveKitVoiceCall';
import { useVoiceChatStream } from './useVoiceChatStream';
import { useVoiceSession } from './useVoiceSession';
import {
  initialVoiceCallState,
  voiceCallReducer,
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
  const [state, dispatch] = useReducer(voiceCallReducer, initialVoiceCallState);
  const mutedRef = useRef(false);
  const activeSelectionRef = useRef<VoiceSelection | null>(null);
  const activeAdapterRef = useRef<VoiceTransportAdapter | null>(null);
  const callSessionAbortRef = useRef<AbortController | null>(null);
  const callThreadIdRef = useRef<string | undefined>(threadId);
  const prevThreadIdRef = useRef<string | undefined>(threadId);

  const queryClient = useQueryClient();
  const config = useVoiceConfiguration(accountId);
  const savedSelection = useVoicePreferences((store) => store.byAccount[accountId]);
  const { asrId, voiceId, speed: resolvedSpeed, transportMode: resolvedTransport } = resolveVoiceSelection(
    config.data,
    savedSelection,
  );
  const speed = normalizeVoiceSpeed(resolvedSpeed);
  const transportMode = normalizeVoiceTransportMode(resolvedTransport);

  const {
    assistantCaptionRef,
    unlock,
    setVolume,
    resetCaptions,
    sendVoiceTurn,
    interrupt: interruptWsStream,
  } = useVoiceChatStream(dispatch);

  const liveKitControls = useLiveKitVoiceCall(dispatch);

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

  const { start: startWsSession, stop: stopWsSession } = useVoiceSession({
    connectionPhase: state.transport === 'ws' ? state.connectionPhase : 'off',
    muted: state.muted,
    aiActive: state.transport === 'ws' && (state.aiStreaming || state.aiPlaying),
    dispatch,
    onNormalUtterance: handleNormalUtterance,
    onBargeInCheck: handleBargeInCheck,
    onBargeInConfirmed: handleBargeInConfirmed,
    onVolumeChange: setVolume,
  });

  const liveKitAdapter = useMemo(
    () => new LiveKitTransportAdapter(liveKitControls),
    [liveKitControls],
  );

  const classicSseAdapter = useMemo(
    () => new ClassicSseTransportAdapter({
      unlockAudio: unlock,
      startSession: startWsSession,
      stopSession: stopWsSession,
      interruptStream: interruptWsStream,
    }),
    [interruptWsStream, startWsSession, stopWsSession, unlock],
  );

  const stop = useCallback(
    (message?: string) => {
      activeSelectionRef.current = null;
      callSessionAbortRef.current?.abort();
      callSessionAbortRef.current = null;
      mutedRef.current = false;
      activeAdapterRef.current = null;
      classicSseAdapter.stop();
      liveKitAdapter.stop();
      dispatch({ type: 'HANG_UP', error: message });
    },
    [classicSseAdapter, liveKitAdapter],
  );

  const toggleMute = useCallback(() => {
    const next = !mutedRef.current;
    mutedRef.current = next;
    dispatch({ type: 'SET_MUTED', muted: next });
    activeAdapterRef.current?.setMuted(next);
  }, []);

  const interrupt = useCallback(() => {
    dispatch({ type: 'INTERRUPT' });
    activeAdapterRef.current?.interrupt();
  }, []);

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

  useEffect(() => {
    const expected = activeSelectionRef.current;
    if (state.connectionPhase === 'off' || !expected || matchesVoiceSelection(expected, { asrId, voiceId })) {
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
  }, [asrId, selectionIsCurrent, state.connectionPhase, stop, voiceId]);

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
    if (transportMode !== 'webrtc') {
      unlock();
    }

    const isCurrent = () => activeSelectionRef.current === selection && selectionIsCurrent(selection);

    if (transportMode !== 'ws') {
      try {
        const activeThreadId = await resolveThreadId();
        if (callAbort.signal.aborted || !isCurrent()) return;
        activeAdapterRef.current = liveKitAdapter;
        dispatch({ type: 'START_CONNECTING', transport: liveKitAdapter.kind });
        const result = await liveKitAdapter.start(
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
          isCurrent,
        );
        if (result.ok) {
          return;
        }
        if (transportMode === 'webrtc') {
          activeAdapterRef.current = null;
          dispatch({ type: 'HANG_UP' });
          toast.error(result.message);
          return;
        }
        // auto 模式下 WebRTC 不可用，无缝回退至经典语音通道
      } catch (err) {
        if (callAbort.signal.aborted) return;
        if (transportMode === 'webrtc') {
          const message = err instanceof Error ? err.message : '连接 LiveKit WebRTC 失败';
          activeAdapterRef.current = null;
          dispatch({ type: 'HANG_UP' });
          toast.error(message);
          return;
        }
      }
    }

    if (callAbort.signal.aborted || !isCurrent()) return;
    activeAdapterRef.current = classicSseAdapter;
    dispatch({ type: 'START_CONNECTING', transport: classicSseAdapter.kind });
    await classicSseAdapter.start(
      {
        threadId: callThreadIdRef.current ?? '',
        asrModelId: asrId,
        voiceId: target.voice_id,
        systemModelId: target.system_model_id,
        speed,
        kbIds,
        models,
      },
      callAbort.signal,
      isCurrent,
    );
  }, [
    accountId,
    asrId,
    classicSseAdapter,
    kbIds,
    liveKitAdapter,
    models,
    onOpenSettings,
    queryClient,
    resetCaptions,
    resolveThreadId,
    selectionIsCurrent,
    speed,
    stop,
    threadId,
    transportMode,
    unlock,
    voiceId,
  ]);

  return {
    state,
    isActive: state.connectionPhase !== 'off',
    voiceLabel,
    transportLabel: state.transport === 'webrtc' ? liveKitAdapter.label : classicSseAdapter.label,
    speed,
    start,
    stop,
    toggleMute,
    interrupt,
  };
}
