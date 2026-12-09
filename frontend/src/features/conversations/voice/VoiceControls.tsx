import { useCallback, useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Mic, MicOff, Settings2, Square, Volume2 } from 'lucide-react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { ModelSelections } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import type { CompletedReply } from '../runtime/reducer';
import { isVoiceSelectionError, previewVoice, synthesizeReply, useVoiceConfiguration, voiceConfigurationKey } from './api';
import {
  matchesVoiceSelection, normalizeVoiceSpeed, resolveVoiceSelection, useVoicePreferences, voicePlaybackTarget, type VoiceSelection,
} from './preferences';
import { extractSpeakableSentences, useStreamingVoiceQueue } from './useStreamingVoiceQueue';
import { useVoiceChatStream } from './useVoiceChatStream';
import { useVoicePlayback } from './useVoicePlayback';
import { useVoiceSession } from './useVoiceSession';

interface StreamingReplySnapshot {
  messageId: string;
  content: string;
  violated: boolean;
}

interface VoiceControlsProps {
  accountId: number;
  threadId?: string;
  completedReply?: CompletedReply;
  streamingReply?: StreamingReplySnapshot;
  isStreaming?: boolean;
  kbIds?: string[];
  models?: ModelSelections;
  busy: boolean;
  interrupted: boolean;
  onTranscript: (text: string) => void;
}

const voiceSettingsChanged = '语音设置已变化，请检查模型和音色，再开启语音';

export function VoiceControls({
  accountId,
  threadId,
  completedReply,
  streamingReply,
  isStreaming = false,
  kbIds = [],
  models = {},
  busy,
  interrupted,
  onTranscript,
}: VoiceControlsProps) {
  const [settingsError, setSettingsError] = useState<string>();
  const handledRun = useRef<string | undefined>(undefined);
  const streamedMessageIdRef = useRef<string | undefined>(undefined);
  const spokenCursorRef = useRef(0);
  const streamedActiveReplyRef = useRef(false);
  const activeSelection = useRef<VoiceSelection | null>(null);
  const prevThreadIdRef = useRef<string | undefined>(threadId);
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const config = useVoiceConfiguration(accountId);
  const savedSelection = useVoicePreferences((state) => state.byAccount[accountId]);
  const { asrId, voiceId, speed: resolvedSpeed } = resolveVoiceSelection(config.data, savedSelection);
  const speed = normalizeVoiceSpeed(resolvedSpeed);
  const { playingKey, error: playbackError, play, stopPlayback, unlockPlayback } = useVoicePlayback();
  const streamQueue = useStreamingVoiceQueue();
  const { clear: clearStreamQueue } = streamQueue;
  const voiceChatStream = useVoiceChatStream();
  const { sendVoiceTurn, interrupt: interruptVoiceStream } = voiceChatStream;
  const isAnyPlaying = Boolean(playingKey) || streamQueue.isPlaying || voiceChatStream.isPlaying;
  const handleVoiceUtterance = useCallback(async (wav: Blob, signal: AbortSignal) => {
    if (!threadId || !asrId || !voiceId) return;
    const target = voicePlaybackTarget(queryClient.getQueryData(voiceConfigurationKey(accountId)), voiceId);
    if (!target) {
      activeSelection.current = null;
      streamedMessageIdRef.current = undefined;
      spokenCursorRef.current = 0;
      streamedActiveReplyRef.current = false;
      stopPlayback();
      clearStreamQueue();
      interruptVoiceStream();
      setSettingsError(voiceSettingsChanged);
      return;
    }
    streamedActiveReplyRef.current = false;
    streamedMessageIdRef.current = undefined;
    spokenCursorRef.current = 0;
    await sendVoiceTurn({
      threadId,
      audio: wav,
      asrModelId: asrId,
      voiceId: target.voice_id,
      systemModelId: target.system_model_id,
      speed,
      kbIds,
      models,
      onRunStarted: (runId) => {
        handledRun.current = runId;
      },
    }, signal);
  }, [accountId, asrId, clearStreamQueue, interruptVoiceStream, kbIds, models, queryClient, sendVoiceTurn, speed, stopPlayback, threadId, voiceId]);
  const { phase, speaking, transcribing, error, start, stop } = useVoiceSession(
    threadId, busy || isAnyPlaying || voiceChatStream.isStreaming || !asrId || !voiceId, onTranscript, handleVoiceUtterance,
  );

  // 异步转写结束时读取最新配置，避免在 React 更新前提交旧选择的文字。
  const selectionIsCurrent = useCallback((selection: VoiceSelection) => matchesVoiceSelection(
    selection,
    resolveVoiceSelection(queryClient.getQueryData(voiceConfigurationKey(accountId)), useVoicePreferences.getState().byAccount[accountId]),
  ), [accountId, queryClient]);

  const stopVoice = useCallback((message?: string) => {
    activeSelection.current = null;
    streamedMessageIdRef.current = undefined;
    spokenCursorRef.current = 0;
    streamedActiveReplyRef.current = false;
    stop();
    stopPlayback();
    clearStreamQueue();
    interruptVoiceStream();
    setSettingsError(message);
  }, [clearStreamQueue, interruptVoiceStream, stop, stopPlayback]);

  // 仅在从一个已有会话切换到另一个会话（或返回草稿新对话）时停止语音；草稿态首次发声建会话时保持连续体验。
  useEffect(() => {
    const prev = prevThreadIdRef.current;
    prevThreadIdRef.current = threadId;
    if (prev !== undefined && prev !== threadId) {
      let cancelled = false;
      queueMicrotask(() => {
        if (!cancelled) stopVoice();
      });
      return () => { cancelled = true; };
    }
    return undefined;
  }, [stopVoice, threadId]);

  const refreshVoiceConfig = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: voiceConfigurationKey(accountId) });
  }, [accountId, queryClient]);

  const onSelectionUnavailable = useCallback(() => {
    stopVoice(voiceSettingsChanged);
    refreshVoiceConfig();
  }, [refreshVoiceConfig, stopVoice]);

  const playReply = useCallback((messageId: string, playbackId: string) => {
    if (!threadId) return;
    const target = voicePlaybackTarget(queryClient.getQueryData(voiceConfigurationKey(accountId)), playbackId);
    if (!target) {
      onSelectionUnavailable();
      return;
    }
    play('reply:' + playbackId, async (signal) => {
      try {
        return await synthesizeReply(threadId, messageId, { ...target, speed }, signal);
      } catch (error) {
        if (!signal.aborted && isVoiceSelectionError(error)) onSelectionUnavailable();
        throw error;
      }
    }, speed);
  }, [accountId, onSelectionUnavailable, play, queryClient, speed, threadId]);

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

  // 语音模式开启期间：边流式生成边按句切分并并发预取播报，合规拦截时立即停播清队。
  useEffect(() => {
    // 当走单连接后端直推 voiceChatStream 时，音频帧已由后端直接下发，不重复走前端二次 HTTP 预取队列。
    if (voiceChatStream.isStreaming || voiceChatStream.isPlaying) return;
    if (phase !== 'active' || !voiceId || !streamingReply) return;
    if (streamingReply.violated) {
      streamQueue.clear();
      streamedActiveReplyRef.current = true;
      return;
    }
    if (!isStreaming && !streamedActiveReplyRef.current) return;
    const expected = activeSelection.current;
    if (!expected || !selectionIsCurrent(expected) || expected.voiceId !== voiceId) return;
    const target = voicePlaybackTarget(queryClient.getQueryData(voiceConfigurationKey(accountId)), voiceId);
    if (!target) return;
    if (streamedMessageIdRef.current !== streamingReply.messageId) {
      streamedMessageIdRef.current = streamingReply.messageId;
      spokenCursorRef.current = 0;
      streamedActiveReplyRef.current = true;
    }
    const { sentences, nextCursor } = extractSpeakableSentences(
      streamingReply.content,
      spokenCursorRef.current,
      !isStreaming,
    );
    if (nextCursor !== spokenCursorRef.current) {
      spokenCursorRef.current = nextCursor;
    }
    for (const sentence of sentences) {
      streamQueue.enqueue(sentence, speed, (text, signal) =>
        previewVoice({ ...target, speed, text }, signal),
      );
    }
  }, [accountId, isStreaming, phase, queryClient, selectionIsCurrent, speed, streamQueue, streamingReply, voiceChatStream.isPlaying, voiceChatStream.isStreaming, voiceId]);

  useEffect(() => {
    if (phase !== 'active' || busy || !voiceId || !completedReply || !threadId) return;
    if (handledRun.current === completedReply.runId) return;
    // 若本轮已通过流式按句队列播报过同一条回复，不再整段重读。
    if (streamedActiveReplyRef.current && streamedMessageIdRef.current === completedReply.messageId) {
      handledRun.current = completedReply.runId;
      streamedActiveReplyRef.current = false;
      return;
    }
    let cancelled = false;
    queueMicrotask(() => {
      const expected = activeSelection.current;
      if (cancelled || !expected || !selectionIsCurrent(expected) || expected.voiceId !== voiceId
          || handledRun.current === completedReply.runId) return;
      handledRun.current = completedReply.runId;
      playReply(completedReply.messageId, voiceId);
    });
    return () => { cancelled = true; };
  }, [busy, completedReply, phase, playReply, selectionIsCurrent, threadId, voiceId]);

  useEffect(() => {
    if (!playingKey || (!busy && voiceId && playingKey === 'reply:' + voiceId)) return;
    let cancelled = false;
    queueMicrotask(() => { if (!cancelled) stopPlayback(); });
    return () => { cancelled = true; };
  }, [busy, playingKey, stopPlayback, voiceId]);

  function openSettings() {
    stopVoice();
    navigate('/settings/voice', {
      state: { returnTo: location.pathname + location.search + location.hash },
    });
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
      streamQueue.unlock();
      voiceChatStream.unlock();
      streamedMessageIdRef.current = undefined;
      spokenCursorRef.current = 0;
      streamedActiveReplyRef.current = false;
      void start(asrId, () => activeSelection.current === selection && selectionIsCurrent(selection), onSelectionUnavailable);
    } else {
      openSettings();
    }
  }

  function toggleReply() {
    if (isAnyPlaying || voiceChatStream.isStreaming) {
      stopPlayback();
      streamQueue.clear();
      voiceChatStream.interrupt();
    } else if (completedReply && voiceId && selectionIsCurrent({ asrId, voiceId })) {
      unlockPlayback();
      playReply(completedReply.messageId, voiceId);
    }
  }

  let status = '';
  if (phase === 'starting') status = '正在启动麦克风';
  if (phase === 'active') {
    if (isAnyPlaying) status = '正在播报';
    else if (interrupted) status = '请处理人工确认';
    else if (busy) status = '等待助手回复';
    else if (transcribing) status = '正在转写';
    else status = speaking ? '正在收听' : '请说话';
  }
  const message = settingsError ?? error ?? playbackError ?? streamQueue.error ?? voiceChatStream.error;
  const feedback = message ?? status;

  return (
    <div className="flex shrink-0 items-center gap-0.5">
      <Button
        variant={phase === 'off' ? 'ghost' : 'secondary'} size="icon" className="size-8 shrink-0"
        title={phase === 'off' ? '开启语音对话' : '关闭语音对话'} aria-label={phase === 'off' ? '开启语音对话' : '关闭语音对话'}
        aria-pressed={phase !== 'off'} disabled={phase === 'off' && busy} onClick={toggleListening}
      >
        {phase === 'off' ? <Mic className="size-4" /> : <MicOff className="size-4" />}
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
      {(isAnyPlaying || voiceChatStream.isStreaming || (completedReply && voiceId)) && (
        <Button
          variant="ghost" size="icon" className="size-8 shrink-0"
          title={(isAnyPlaying || voiceChatStream.isStreaming) ? '打断播报' : '朗读最近回复'}
          aria-label={(isAnyPlaying || voiceChatStream.isStreaming) ? '打断播报' : '朗读最近回复'}
          disabled={!isAnyPlaying && !voiceChatStream.isStreaming && (busy || transcribing)} onClick={toggleReply}
        >
          {(isAnyPlaying || voiceChatStream.isStreaming) ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
        </Button>
      )}
      {feedback ? (
        <span
          role={message ? 'alert' : 'status'}
          title={feedback}
          className={
            message
              ? 'ml-1 max-w-18 truncate text-xs text-red-700 sm:max-w-40'
              : 'ml-1 max-w-18 truncate text-xs text-slate-500 sm:max-w-32'
          }
        >
          {feedback}
        </span>
      ) : null}
    </div>
  );
}
