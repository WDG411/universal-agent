import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { AnimatePresence } from 'motion/react';
import { PhoneCall, Settings2 } from 'lucide-react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { ModelSelections } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { evaluateVoiceBargeIn, isVoiceSelectionError, useVoiceConfiguration, voiceConfigurationKey } from './api';
import {
  matchesVoiceSelection, normalizeVoiceSpeed, resolveVoiceSelection, useVoicePreferences, voicePlaybackTarget, type VoiceSelection,
} from './preferences';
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
  kbIds = [],
  models = {},
  busy,
  onEnsureThread,
}: VoiceControlsProps) {
  const [muted, setMuted] = useState(false);
  const [settingsError, setSettingsError] = useState<string>();
  const activeSelection = useRef<VoiceSelection | null>(null);
  const callSessionAbortRef = useRef<AbortController | null>(null);
  const callThreadIdRef = useRef<string | undefined>(threadId);
  const prevThreadIdRef = useRef<string | undefined>(threadId);

  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const config = useVoiceConfiguration(accountId);
  const savedSelection = useVoicePreferences((state) => state.byAccount[accountId]);
  const { asrId, voiceId, speed: resolvedSpeed } = resolveVoiceSelection(config.data, savedSelection);
  const speed = normalizeVoiceSpeed(resolvedSpeed);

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
    phase,
    speaking,
    checkingBargeIn,
    bargeInHint,
    error: sessionError,
    start,
    stop,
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
    setMuted(false);
    stop();
    interrupt();
    setSettingsError(message);
  }, [interrupt, stop]);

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

  useEffect(() => {
    const expected = activeSelection.current;
    if (phase === 'off' || !expected || matchesVoiceSelection(expected, { asrId, voiceId })) return;
    let cancelled = false;
    queueMicrotask(() => {
      if (cancelled || activeSelection.current !== expected || selectionIsCurrent(expected)) return;
      hangUp(voiceSettingsChanged);
    });
    return () => { cancelled = true; };
  }, [asrId, hangUp, phase, selectionIsCurrent, voiceId]);

  function openSettings() {
    hangUp();
    navigate('/settings/voice', {
      state: { returnTo: location.pathname + location.search + location.hash },
    });
  }

  function startCall() {
    if (!asrId || !voiceId) {
      openSettings();
      return;
    }
    const selection = { asrId, voiceId };
    if (!selectionIsCurrent(selection)) {
      openSettings();
      return;
    }
    callSessionAbortRef.current?.abort();
    callSessionAbortRef.current = new AbortController();
    activeSelection.current = selection;
    callThreadIdRef.current = threadId;
    setMuted(false);
    setSettingsError(undefined);
    resetCaptions();
    unlock();
    void start(() => activeSelection.current === selection && selectionIsCurrent(selection));
  }

  const combinedError = settingsError ?? sessionError ?? streamError;

  return (
    <>
      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon"
          className="size-8 shrink-0"
          title="开启实时语音通话"
          aria-label="开启实时语音通话"
          disabled={phase === 'off' && busy}
          onClick={startCall}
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
        {phase !== 'off' && (
          <VoiceCallOverlay
            phase={phase}
            voiceLabel={voiceLabel}
            speed={speed}
            kbCount={kbIds.length}
            muted={muted}
            userSpeaking={speaking}
            aiStreaming={isStreaming}
            aiPlaying={isPlaying}
            checkingBargeIn={checkingBargeIn}
            bargeInHint={bargeInHint}
            lastTranscript={lastTranscript}
            assistantCaption={assistantCaption}
            error={combinedError}
            onToggleMute={() => setMuted((prev) => !prev)}
            onManualInterrupt={interrupt}
            onOpenSettings={openSettings}
            onHangUp={() => hangUp()}
          />
        )}
      </AnimatePresence>
    </>
  );
}
