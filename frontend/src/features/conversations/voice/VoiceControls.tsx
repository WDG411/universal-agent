import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { AnimatePresence } from 'motion/react';
import { PhoneCall, Settings2 } from 'lucide-react';
import { useLocation, useNavigate } from 'react-router-dom';
import { toast } from 'sonner';
import type { ModelSelections } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { evaluateVoiceBargeIn, isVoiceSelectionError, useVoiceConfiguration, voiceConfigurationKey } from './api';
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
import { useVoiceSession } from './useVoiceSession';
import { VoiceCallOverlay } from './VoiceCallOverlay';

interface VoiceControlsProps {
  accountId: number;
  threadId?: string;
  kbIds?: string[];
  models?: ModelSelections;
  busy: boolean;
  onEnsureThread: () => Promise<string>;
}

type ActiveTransport = 'webrtc' | 'ws';

const EMPTY_IDS: string[] = [];
const EMPTY_MODELS: ModelSelections = {};
const voiceSettingsChanged = '语音设置已变化，请检查模型和音色，再开启语音通话';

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

export function VoiceControls({
  accountId,
  threadId,
  kbIds = EMPTY_IDS,
  models = EMPTY_MODELS,
  busy,
  onEnsureThread,
}: VoiceControlsProps) {
  const [muted, setMuted] = useState(false);
  const mutedRef = useRef(false);
  const [settingsError, setSettingsError] = useState<string>();
  const [activeTransport, setActiveTransport] = useState<ActiveTransport>('ws');
  const activeSelection = useRef<VoiceSelection | null>(null);
  const callSessionAbortRef = useRef<AbortController | null>(null);
  const callThreadIdRef = useRef<string | undefined>(threadId);
  const prevThreadIdRef = useRef<string | undefined>(threadId);

  const location = useLocation();
  const navigate = useNavigate();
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
    interrupt,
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

  const selectionIsCurrent = useCallback((selection: VoiceSelection) => matchesVoiceSelection(
    selection,
    resolveVoiceSelection(queryClient.getQueryData(voiceConfigurationKey(accountId)), useVoicePreferences.getState().byAccount[accountId]),
  ), [accountId, queryClient]);

  const resolveThreadId = useCallback(async () => {
    if (callThreadIdRef.current) return callThreadIdRef.current;
    const created = await onEnsureThread();
    callThreadIdRef.current = created;
    return created;
  }, [onEnsureThread]);

  const dispatchVoiceTurn = useCallback(async (input: { audio?: Blob; text?: string }, signal?: AbortSignal) => {
    const linked = createLinkedAbortController(callSessionAbortRef.current?.signal, signal);
    try {
      if (linked.signal.aborted || !asrId || !voiceId) return;
      const target = voicePlaybackTarget(queryClient.getQueryData(voiceConfigurationKey(accountId)), voiceId);
      if (!target) {
        setSettingsError(voiceSettingsChanged);
        return;
      }
      const activeThreadId = await resolveThreadId();
      if (linked.signal.aborted) return;
      await sendVoiceTurn({
        threadId: activeThreadId,
        audio: input.audio,
        text: input.text,
        asrModelId: asrId,
        voiceId: target.voice_id,
        systemModelId: target.system_model_id,
        speed,
        kbIds,
        models,
      }, linked.signal);
    } catch (err) {
      if (linked.signal.aborted) return;
      if (isVoiceSelectionError(err)) {
        setSettingsError(voiceSettingsChanged);
        void queryClient.invalidateQueries({ queryKey: voiceConfigurationKey(accountId) });
      }
    } finally {
      linked.dispose();
    }
  }, [accountId, asrId, kbIds, models, queryClient, resolveThreadId, sendVoiceTurn, speed, voiceId]);

  const handleNormalUtterance = useCallback(async (wav: Blob, signal: AbortSignal) => {
    await dispatchVoiceTurn({ audio: wav }, signal);
  }, [dispatchVoiceTurn]);

  const handleBargeInCheck = useCallback(async (wav: Blob, signal: AbortSignal) => {
    if (!asrId) return { action: 'ignore' as const, text: '', reason: 'no_asr' };
    return evaluateVoiceBargeIn(asrId, wav, assistantCaptionRef.current, models, signal);
  }, [asrId, assistantCaptionRef, models]);

  const handleBargeInConfirmed = useCallback((text: string) => {
    const sessionSignal = callSessionAbortRef.current?.signal;
    if (sessionSignal?.aborted) return;
    // 语义确认有效打断：立刻中止旧流并直接携带已转写文本进入新轮次（零二次 ASR）
    interrupt();
    void dispatchVoiceTurn({ text }, sessionSignal);
  }, [dispatchVoiceTurn, interrupt]);

  const {
    phase: wsPhase,
    speaking: wsSpeaking,
    checkingBargeIn,
    bargeInHint,
    error: sessionError,
    start: startWsSession,
    stop: stopWsSession,
  } = useVoiceSession({
    muted,
    aiActive: isStreaming || isPlaying,
    onNormalUtterance: handleNormalUtterance,
    onBargeInCheck: handleBargeInCheck,
    onBargeInConfirmed: handleBargeInConfirmed,
    onVolumeChange: setVolume,
  });

  const hangUp = useCallback((message?: string) => {
    activeSelection.current = null;
    callSessionAbortRef.current?.abort();
    callSessionAbortRef.current = null;
    mutedRef.current = false;
    setMuted(false);
    stopWsSession();
    interrupt();
    stopLiveKitCall();
    setSettingsError(message);
  }, [interrupt, stopLiveKitCall, stopWsSession]);

  // 静音状态同步至 WebRTC 通道（避免在 state updater 中触发外部副作用）
  const toggleMute = useCallback(() => {
    const next = !mutedRef.current;
    mutedRef.current = next;
    setMuted(next);
    if (activeTransport === 'webrtc') {
      setLiveKitMuted(next);
    }
  }, [activeTransport, setLiveKitMuted]);

  const handleManualInterrupt = useCallback(() => {
    if (activeTransport === 'webrtc') {
      interruptLiveKitCall();
    } else {
      interrupt();
    }
  }, [activeTransport, interrupt, interruptLiveKitCall]);

  // 从一个已有会话切换到另一个会话时自动挂断通话；草稿态首次发声建会话时保持连续通话
  useEffect(() => {
    const prev = prevThreadIdRef.current;
    prevThreadIdRef.current = threadId;
    if (prev !== undefined && prev !== threadId) {
      let cancelled = false;
      queueMicrotask(() => {
        if (!cancelled) hangUp();
      });
      return () => { cancelled = true; };
    }
    return undefined;
  }, [hangUp, threadId]);

  const effectivePhase = activeTransport === 'webrtc' ? liveKitPhase : wsPhase;

  useEffect(() => {
    const expected = activeSelection.current;
    if (effectivePhase === 'off' || !expected || matchesVoiceSelection(expected, { asrId, voiceId })) return;
    let cancelled = false;
    queueMicrotask(() => {
      if (cancelled || activeSelection.current !== expected || selectionIsCurrent(expected)) return;
      hangUp(voiceSettingsChanged);
    });
    return () => { cancelled = true; };
  }, [asrId, effectivePhase, hangUp, selectionIsCurrent, voiceId]);

  function openSettings() {
    hangUp();
    navigate('/settings/voice', {
      state: { returnTo: location.pathname + location.search + location.hash },
    });
  }

  async function startCall() {
    if (!asrId || !voiceId) {
      openSettings();
      return;
    }
    const selection = { asrId, voiceId };
    if (!selectionIsCurrent(selection)) {
      openSettings();
      return;
    }
    const target = voicePlaybackTarget(queryClient.getQueryData(voiceConfigurationKey(accountId)), voiceId);
    if (!target) {
      openSettings();
      return;
    }

    callSessionAbortRef.current?.abort();
    const callAbort = new AbortController();
    callSessionAbortRef.current = callAbort;
    activeSelection.current = selection;
    callThreadIdRef.current = threadId;
    mutedRef.current = false;
    setMuted(false);
    setSettingsError(undefined);
    resetCaptions();
    resetLiveKitCaptions();
    if (transportMode !== 'webrtc') {
      unlock();
    }

    const isCurrent = () => activeSelection.current === selection && selectionIsCurrent(selection);

    if (transportMode !== 'ws') {
      try {
        const activeThreadId = await resolveThreadId();
        if (callAbort.signal.aborted || !isCurrent()) return;
        setActiveTransport('webrtc');
        const result = await startLiveKitCall({
          threadId: activeThreadId,
          asrModelId: asrId,
          voiceId: target.voice_id,
          systemModelId: target.system_model_id,
          speed,
          kbIds,
          models,
        }, callAbort.signal);
        if (result.ok) {
          return;
        }
        if (transportMode === 'webrtc') {
          setSettingsError(result.message);
          toast.error(result.message);
          return;
        }
        // auto 模式下 WebRTC 不可用，无缝回退至经典语音通道
      } catch (err) {
        if (callAbort.signal.aborted) return;
        if (transportMode === 'webrtc') {
          const message = err instanceof Error ? err.message : '连接 LiveKit WebRTC 失败';
          setSettingsError(message);
          toast.error(message);
          return;
        }
      }
    }

    if (callAbort.signal.aborted || !isCurrent()) return;
    setActiveTransport('ws');
    unlock();
    void startWsSession(isCurrent);
  }

  const isWebRtc = activeTransport === 'webrtc';
  const combinedError = settingsError ?? (isWebRtc ? liveKitError : (sessionError ?? streamError));

  return (
    <>
      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon"
          className="size-8 shrink-0"
          title="开启实时语音通话"
          aria-label="开启实时语音通话"
          disabled={effectivePhase === 'off' && busy}
          onClick={() => void startCall()}
        >
          <PhoneCall className="size-4" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          className="hidden size-8 shrink-0 sm:inline-flex"
          title="打开语音设置"
          aria-label="打开语音设置"
          onClick={openSettings}
        >
          <Settings2 className="size-4" />
        </Button>
      </div>

      <AnimatePresence>
        {effectivePhase !== 'off' && (
          <VoiceCallOverlay
            phase={effectivePhase}
            voiceLabel={voiceLabel}
            transportLabel={isWebRtc ? 'WebRTC' : '经典通道'}
            speed={speed}
            kbCount={kbIds.length}
            muted={muted}
            userSpeaking={isWebRtc ? (muted ? false : liveKitSpeaking) : wsSpeaking}
            aiStreaming={isWebRtc ? liveKitIsStreaming : isStreaming}
            aiPlaying={isWebRtc ? liveKitIsPlaying : isPlaying}
            checkingBargeIn={isWebRtc ? false : checkingBargeIn}
            bargeInHint={isWebRtc ? undefined : bargeInHint}
            lastTranscript={isWebRtc ? liveKitLastTranscript : lastTranscript}
            assistantCaption={isWebRtc ? liveKitAssistantCaption : assistantCaption}
            error={combinedError}
            onToggleMute={toggleMute}
            onManualInterrupt={handleManualInterrupt}
            onOpenSettings={openSettings}
            onHangUp={() => hangUp()}
          />
        )}
      </AnimatePresence>
    </>
  );
}
