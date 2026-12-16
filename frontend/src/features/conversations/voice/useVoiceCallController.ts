// 实时语音通话统一控制器 Hook：
// 基于纯 LiveKit WebRTC（LiveKitTransportAdapter）驱动单一数据源 voiceCallReducer，
// 编排连接生命周期、重入防抖锁、静音/打断与配置变更自动挂断。

import { useCallback, useEffect, useMemo, useReducer, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import type { ModelSelections } from '@/protocol/api';
import {
  useVoiceConfiguration,
  voiceConfigurationKey,
} from './api';
import {
  matchesVoiceSelection,
  normalizeVoiceSpeed,
  resolveVoiceSelection,
  useVoicePreferences,
  voicePlaybackTarget,
  type VoiceSelection,
} from './preferences';
import {
  LiveKitTransportAdapter,
  type VoiceTransportAdapter,
} from './transportAdapter';
import { useLiveKitVoiceCall } from './useLiveKitVoiceCall';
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
  resumeAudioPlayback: () => Promise<void>;
}

const VOICE_SETTINGS_CHANGED = '语音设置已变化，请检查模型和音色，再开启语音通话';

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
  const startingRef = useRef(false);
  const activeSelectionRef = useRef<VoiceSelection | null>(null);
  const lastConfigSignatureRef = useRef<string | null>(null);
  const activeAdapterRef = useRef<VoiceTransportAdapter | null>(null);
  const callSessionAbortRef = useRef<AbortController | null>(null);
  const callThreadIdRef = useRef<string | undefined>(threadId);
  const prevThreadIdRef = useRef<string | undefined>(threadId);

  const queryClient = useQueryClient();
  const config = useVoiceConfiguration(accountId);
  const savedSelection = useVoicePreferences((store) => store.byAccount[accountId]);
  const { asrId, voiceId, speed: resolvedSpeed } = resolveVoiceSelection(
    config.data,
    savedSelection,
  );
  const speed = normalizeVoiceSpeed(resolvedSpeed);

  const handleTransportDisconnected = useCallback(() => {
    startingRef.current = false;
    activeAdapterRef.current = null;
    activeSelectionRef.current = null;
    lastConfigSignatureRef.current = null;
    mutedRef.current = false;
    callSessionAbortRef.current = null;
  }, []);

  const liveKitControls = useLiveKitVoiceCall(dispatch, {
    onDisconnected: handleTransportDisconnected,
  });

  useEffect(() => {
    if (threadId) callThreadIdRef.current = threadId;
  }, [threadId]);

  useEffect(() => () => {
    startingRef.current = false;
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

  const liveKitAdapter = useMemo(
    () => new LiveKitTransportAdapter(liveKitControls),
    [liveKitControls],
  );

  const stop = useCallback(
    (message?: string) => {
      startingRef.current = false;
      activeSelectionRef.current = null;
      lastConfigSignatureRef.current = null;
      callSessionAbortRef.current?.abort();
      callSessionAbortRef.current = null;
      mutedRef.current = false;
      activeAdapterRef.current = null;
      liveKitAdapter.stop();
      dispatch({ type: 'HANG_UP', error: message });
    },
    [liveKitAdapter],
  );

  const toggleMute = useCallback(() => {
    const next = !mutedRef.current;
    mutedRef.current = next;
    dispatch({ type: 'SET_MUTED', muted: next });
    activeAdapterRef.current?.setMuted(next);
  }, []);

  const interrupt = useCallback(() => {
    dispatch({ type: 'INTERRUPT', hint: '已手动打断' });
    activeAdapterRef.current?.interrupt();
  }, []);

  const resumeAudioPlayback = useCallback(async () => {
    await activeAdapterRef.current?.resumeAudioPlayback();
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

  // 通话中支持热更新音色/语速/知识库/模型（对齐 Android session_start），仅在 ASR 变化或音色失效时自动挂断
  useEffect(() => {
    const expected = activeSelectionRef.current;
    const adapter = activeAdapterRef.current;
    if (state.connectionPhase !== 'active' || !expected || !adapter) {
      return;
    }
    const asrChanged = expected.asrId !== asrId;
    const target = voiceId
      ? voicePlaybackTarget(queryClient.getQueryData(voiceConfigurationKey(accountId)), voiceId)
      : undefined;
    if (asrChanged || !voiceId || !target) {
      let cancelled = false;
      queueMicrotask(() => {
        if (cancelled || activeSelectionRef.current !== expected || selectionIsCurrent(expected)) return;
        stop(VOICE_SETTINGS_CHANGED);
      });
      return () => {
        cancelled = true;
      };
    }
    const activeThreadId = callThreadIdRef.current;
    if (!activeThreadId) return;
    const configSignature = JSON.stringify({
      threadId: activeThreadId,
      voiceId,
      speed,
      kbIds,
      models,
    });
    if (lastConfigSignatureRef.current === configSignature) {
      return undefined;
    }
    lastConfigSignatureRef.current = configSignature;
    const nextSelection: VoiceSelection = { asrId, voiceId, speed };
    activeSelectionRef.current = nextSelection;
    adapter.updateSessionConfig({
      threadId: activeThreadId,
      voiceId: target.voice_id,
      systemModelId: target.system_model_id,
      speed,
      kbIds,
      models,
    });
    return undefined;
  }, [accountId, asrId, kbIds, models, queryClient, selectionIsCurrent, speed, state.connectionPhase, stop, voiceId]);

  const start = useCallback(async () => {
    if (startingRef.current || activeAdapterRef.current) {
      return;
    }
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

    startingRef.current = true;
    callSessionAbortRef.current?.abort();
    const callAbort = new AbortController();
    callSessionAbortRef.current = callAbort;
    activeSelectionRef.current = selection;
    callThreadIdRef.current = threadId;
    mutedRef.current = false;

    const isCurrent = () => activeSelectionRef.current === selection && selectionIsCurrent(selection);

    try {
      const activeThreadId = await resolveThreadId();
      if (callAbort.signal.aborted || !isCurrent()) return;
      lastConfigSignatureRef.current = JSON.stringify({
        threadId: activeThreadId,
        voiceId,
        speed,
        kbIds,
        models,
      });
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
      if (!result.ok) {
        if (callAbort.signal.aborted) return;
        activeAdapterRef.current = null;
        activeSelectionRef.current = null;
        mutedRef.current = false;
        dispatch({ type: 'HANG_UP' });
        toast.error(result.message);
      }
    } catch (err) {
      if (callAbort.signal.aborted) return;
      const message = err instanceof Error ? err.message : '连接 LiveKit WebRTC 失败';
      activeAdapterRef.current = null;
      activeSelectionRef.current = null;
      mutedRef.current = false;
      dispatch({ type: 'HANG_UP' });
      toast.error(message);
    } finally {
      startingRef.current = false;
    }
  }, [
    accountId,
    asrId,
    kbIds,
    liveKitAdapter,
    models,
    onOpenSettings,
    queryClient,
    resolveThreadId,
    selectionIsCurrent,
    speed,
    stop,
    threadId,
    voiceId,
  ]);

  return {
    state,
    isActive: state.connectionPhase !== 'off',
    voiceLabel,
    transportLabel: liveKitAdapter.label,
    speed,
    start,
    stop,
    toggleMute,
    interrupt,
    resumeAudioPlayback,
  };
}
