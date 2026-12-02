import { useCallback, useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Mic, MicOff, Settings2, Square, Volume2 } from 'lucide-react';
import { Button } from '@/shared/components/ui/Button';
import type { CompletedReply } from '../runtime/reducer';
import { isVoiceSelectionError, previewVoice, synthesizeReply, useVoiceConfiguration, voiceConfigurationKey } from './api';
import { isVoiceAvailable, matchesVoiceSelection, resolveVoiceSelection, useVoicePreferences, type VoiceSelection } from './preferences';
import { useVoicePlayback } from './useVoicePlayback';
import { useVoiceSession } from './useVoiceSession';
import { VoiceSettings } from './VoiceSettings';

interface VoiceControlsProps {
  accountId: number;
  threadId: string;
  completedReply?: CompletedReply;
  busy: boolean;
  interrupted: boolean;
  onTranscript: (text: string) => void;
}

const voiceSettingsChanged = '语音设置已变化，请检查模型和音色，再开启语音。';

export function VoiceControls({ accountId, threadId, completedReply, busy, interrupted, onTranscript }: VoiceControlsProps) {
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsError, setSettingsError] = useState<string>();
  const handledRun = useRef<string | undefined>(undefined);
  const activeSelection = useRef<VoiceSelection | null>(null);
  const queryClient = useQueryClient();
  const config = useVoiceConfiguration(accountId);
  const savedSelection = useVoicePreferences((state) => state.byAccount[accountId]);
  const select = useVoicePreferences((state) => state.select);
  const { asrId, voiceId } = resolveVoiceSelection(config.data, savedSelection);
  const { playingKey, error: playbackError, play, stopPlayback, unlockPlayback } = useVoicePlayback();
  const { phase, speaking, transcribing, error, start, stop } = useVoiceSession(
    threadId, busy || settingsOpen || Boolean(playingKey) || !asrId || !voiceId, onTranscript,
  );

  // 异步转写结束时读取最新配置，避免在 React 更新前提交旧选择的文字。
  const selectionIsCurrent = useCallback((selection: VoiceSelection) => matchesVoiceSelection(
    selection,
    resolveVoiceSelection(queryClient.getQueryData(voiceConfigurationKey(accountId)), useVoicePreferences.getState().byAccount[accountId]),
  ), [accountId, queryClient]);

  const stopVoice = useCallback((message?: string) => {
    activeSelection.current = null;
    stop();
    stopPlayback();
    setSettingsError(message);
  }, [stop, stopPlayback]);

  const refreshVoiceConfig = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: voiceConfigurationKey(accountId) });
  }, [accountId, queryClient]);

  const onSelectionUnavailable = useCallback(() => {
    stopVoice(voiceSettingsChanged);
    refreshVoiceConfig();
  }, [refreshVoiceConfig, stopVoice]);

  const playReply = useCallback((messageId: string, profileId: string) => {
    play('reply:' + profileId, async (signal) => {
      try {
        return await synthesizeReply(threadId, messageId, profileId, signal);
      } catch (error) {
        if (!signal.aborted && isVoiceSelectionError(error)) onSelectionUnavailable();
        throw error;
      }
    });
  }, [onSelectionUnavailable, play, threadId]);

  useEffect(() => {
    const expected = activeSelection.current;
    if (phase === 'off' || !expected || matchesVoiceSelection(expected, { asrId, voiceId })) return;
    let cancelled = false;
    queueMicrotask(() => {
      if (cancelled || activeSelection.current !== expected || selectionIsCurrent(expected)) return;
      stopVoice(voiceSettingsChanged);
    });
    return () => { cancelled = true; };
  }, [asrId, phase, selectionIsCurrent, stopVoice, voiceId]);

  useEffect(() => {
    if (phase !== 'active' || busy || settingsOpen || !voiceId || !completedReply) return;
    if (handledRun.current === completedReply.runId) return;
    // 仅消费本次语音会话里新的审核终稿。
    let cancelled = false;
    queueMicrotask(() => {
      const expected = activeSelection.current;
      if (cancelled || !expected || !selectionIsCurrent(expected) || expected.voiceId !== voiceId
          || handledRun.current === completedReply.runId) return;
      handledRun.current = completedReply.runId;
      playReply(completedReply.messageId, voiceId);
    });
    return () => { cancelled = true; };
  }, [busy, completedReply, phase, playReply, selectionIsCurrent, settingsOpen, voiceId]);

  useEffect(() => {
    if (!playingKey) return;
    const data = config.data;
    const available = playingKey.startsWith('sample:') && data?.voices.some((voice) =>
      playingKey === 'sample:' + voice.id && isVoiceAvailable(voice, data),
    );
    if (available || (!busy && voiceId && playingKey === 'reply:' + voiceId)) return;
    let cancelled = false;
    queueMicrotask(() => { if (!cancelled) stopPlayback(); });
    return () => { cancelled = true; };
  }, [busy, config.data, playingKey, stopPlayback, voiceId]);

  function openSettings() {
    stopVoice();
    setSettingsOpen(true);
    void config.refetch();
  }

  function toggleListening() {
    if (phase !== 'off') {
      stopVoice();
    } else if (asrId && voiceId) {
      const selection = { asrId, voiceId };
      if (!selectionIsCurrent(selection)) {
        openSettings();
        return;
      }
      activeSelection.current = selection;
      handledRun.current = completedReply?.runId;
      setSettingsError(undefined);
      unlockPlayback();
      void start(asrId, () => activeSelection.current === selection && selectionIsCurrent(selection), onSelectionUnavailable);
    } else {
      openSettings();
    }
  }

  function toggleReply() {
    if (playingKey) {
      stopPlayback();
    } else if (completedReply && voiceId && selectionIsCurrent({ asrId, voiceId })) {
      unlockPlayback();
      playReply(completedReply.messageId, voiceId);
    }
  }

  function togglePreview(id: string) {
    const key = 'sample:' + id;
    if (playingKey === key) {
      stopPlayback();
    } else {
      unlockPlayback();
      play(key, async (signal) => {
        try {
          return await previewVoice(id, signal);
        } catch (error) {
          if (!signal.aborted && isVoiceSelectionError(error)) refreshVoiceConfig();
          throw error;
        }
      });
    }
  }

  let status = '';
  if (phase === 'starting') status = '正在启动麦克风';
  if (phase === 'active') {
    if (playingKey) status = '正在播报';
    else if (interrupted) status = '请处理人工确认';
    else if (busy) status = '等待助手回复';
    else if (transcribing) status = '正在转写';
    else status = speaking ? '正在收听' : '请说话';
  }
  const message = settingsError ?? error ?? (!settingsOpen ? playbackError : undefined);

  return (
    <div className="flex min-w-0 items-center gap-0.5">
      <Button
        variant={phase === 'off' ? 'ghost' : 'secondary'} size="icon" className="size-8 shrink-0"
        title={phase === 'off' ? '开启语音对话' : '关闭语音对话'} aria-label={phase === 'off' ? '开启语音对话' : '关闭语音对话'}
        aria-pressed={phase !== 'off'} disabled={phase === 'off' && busy} onClick={toggleListening}
      >
        {phase === 'off' ? <Mic className="size-4" /> : <MicOff className="size-4" />}
      </Button>
      <Button variant="ghost" size="icon" className="size-8 shrink-0" title="语音设置" aria-label="语音设置" onClick={openSettings}>
        <Settings2 className="size-4" />
      </Button>
      {(playingKey?.startsWith('reply:') || (completedReply && voiceId)) && (
        <Button
          variant="ghost" size="icon" className="size-8 shrink-0"
          title={playingKey ? '停止播报' : '朗读最近回复'} aria-label={playingKey ? '停止播报' : '朗读最近回复'}
          disabled={!playingKey && (busy || transcribing)} onClick={toggleReply}
        >
          {playingKey ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
        </Button>
      )}
      <span role={message ? 'alert' : 'status'} title={message ?? status} className={message ? 'ml-1 max-w-20 truncate text-xs text-red-700 sm:max-w-48' : 'ml-1 max-w-24 truncate text-xs text-slate-500'}>
        {message ?? status}
      </span>
      {settingsOpen && (
        <VoiceSettings
          config={config.data} loadError={config.error?.message} loading={config.isPending} asrId={asrId} voiceId={voiceId}
          previewId={playingKey?.startsWith('sample:') ? playingKey.slice(7) : undefined} playbackError={playbackError}
          onAsrChange={(id) => select(accountId, { asrId: id })} onVoiceChange={(id) => select(accountId, { voiceId: id })} onPreview={togglePreview}
          onClose={() => { stopPlayback(); setSettingsOpen(false); }}
        />
      )}
    </div>
  );
}
