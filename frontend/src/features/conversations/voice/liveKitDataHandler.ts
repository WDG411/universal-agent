// LiveKit DataChannel 下行信令路由器（从 useLiveKitVoiceCall 解耦，严格对齐 Android LiveKitVoiceTransport）：
// 统一处理 11 种 Proto3 oneof JSON 事件，通过 VoiceTurnGate 屏蔽打断后的旧轮次残帧，
// 并驱动 voiceCallReducer、远端音量闪避/柔打断以及聊天记录同步。

import type { Dispatch } from 'react';
import type { VoiceDataChannelEvent } from '@/protocol/voice';
import { notifyUnauthorized } from '@/shared/api/token';
import type { ThreadSyncFacade } from '../runtime/threadSyncFacade';
import type { VoiceCallAction } from './voiceCallReducer';
import type { VoiceTurnGate } from './voiceTurnGate';

export interface VoiceDataHandlerContext {
  dispatch: Dispatch<VoiceCallAction>;
  threadSync: ThreadSyncFacade;
  turnGate: VoiceTurnGate;
  getThreadId: () => string | undefined;
  setThreadIdIfEmpty: (threadId: string) => void;
  isMuted: () => boolean;
  getPrevUserSpeaking: () => boolean;
  setUserSpeakingFlags: (speaking: boolean) => void;
  setSoftPaused: (paused: boolean) => void;
  isSoftPaused: () => boolean;
  setAiActive: (active: boolean) => void;
  isAiOrRemoteActive: () => boolean;
  clearRemoteSpeaking: () => void;
  applyFullVolume: () => void;
  applyMutedVolume: () => void;
  syncVolume: () => void;
  clearPlayoutTailTimer: () => void;
  schedulePlayoutTailClear: () => void;
  markSessionActive: () => void;
  handleSessionRevoked: () => void;
}

export function handleVoiceDataChannelEvent(
  event: VoiceDataChannelEvent,
  ctx: VoiceDataHandlerContext,
): void {
  const activeThreadId = ctx.getThreadId();
  const { dispatch, threadSync, turnGate } = ctx;

  switch (event.type) {
    case 'session_ready': {
      if (event.thread_id) {
        ctx.setThreadIdIfEmpty(event.thread_id);
      }
      ctx.setUserSpeakingFlags(false);
      dispatch({ type: 'SET_USER_SPEAKING', speaking: false });
      ctx.markSessionActive();
      break;
    }
    case 'vad_state': {
      if (ctx.isMuted()) {
        ctx.setUserSpeakingFlags(false);
        break;
      }
      const wasSpeaking = ctx.getPrevUserSpeaking();
      ctx.setUserSpeakingFlags(event.speaking);
      dispatch({ type: 'SET_USER_SPEAKING', speaking: event.speaking });
      ctx.syncVolume();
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
      ctx.setUserSpeakingFlags(false);
      ctx.setSoftPaused(false);
      ctx.setAiActive(true);
      ctx.syncVolume();
      dispatch({ type: 'SET_USER_SPEAKING', speaking: false });
      dispatch({ type: 'SET_TRANSCRIPT', text: event.text });
      dispatch({ type: 'SET_ASSISTANT_CAPTION', text: '' });
      dispatch({ type: 'SET_AI_STREAMING', streaming: true });
      if (activeThreadId) {
        threadSync.pushUserMessage(activeThreadId, event.text);
      }
      break;
    }
    case 'turn_start': {
      const resolvedTurnId =
        turnGate.onTurnStart(event.turn_id ?? `livekit-turn-${Date.now()}`) ??
        `livekit-turn-${Date.now()}`;
      ctx.clearPlayoutTailTimer();
      ctx.setUserSpeakingFlags(false);
      ctx.setSoftPaused(false);
      ctx.setAiActive(true);
      ctx.syncVolume();
      dispatch({ type: 'SET_USER_SPEAKING', speaking: false });
      dispatch({ type: 'SET_ASSISTANT_CAPTION', text: '' });
      dispatch({ type: 'SET_AI_STREAMING', streaming: true });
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
      ctx.clearPlayoutTailTimer();
      ctx.setAiActive(true);
      if (!ctx.isSoftPaused()) {
        ctx.syncVolume();
      }
      dispatch({ type: 'APPEND_ASSISTANT_CAPTION', chunk: event.content });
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
      if (!ctx.isAiOrRemoteActive()) break;
      ctx.setSoftPaused(true);
      ctx.applyMutedVolume();
      dispatch({ type: 'SOFT_PAUSE', hint: event.reason });
      break;
    }
    case 'resume_playback': {
      if (!turnGate.shouldAccept('resume_playback', event.turn_id)) break;
      ctx.setSoftPaused(false);
      ctx.setAiActive(true);
      ctx.syncVolume();
      dispatch({ type: 'RESUME_PLAYBACK' });
      break;
    }
    case 'hard_cancel': {
      if (!turnGate.hardCancel(event.turn_id)) break;
      ctx.clearPlayoutTailTimer();
      ctx.setSoftPaused(false);
      ctx.setAiActive(false);
      ctx.clearRemoteSpeaking();
      ctx.setUserSpeakingFlags(false);
      ctx.applyFullVolume();
      dispatch({ type: 'INTERRUPT', hint: '已打断' });
      threadSync.markCancelled(activeThreadId);
      break;
    }
    case 'turn_done': {
      const doneResult = turnGate.onDone(event.turn_id);
      if (!doneResult.accepted) break;
      const completedRunId = doneResult.completedTurnId;
      ctx.setSoftPaused(false);
      ctx.applyFullVolume();
      dispatch({ type: 'SET_AI_STREAMING', streaming: false });
      if (event.ttfa_ms !== undefined || event.e2e_ms !== undefined) {
        dispatch({
          type: 'SET_TURN_METRICS',
          ttfaMs: event.ttfa_ms,
          e2eMs: event.e2e_ms,
        });
      }
      ctx.clearPlayoutTailTimer();
      if (ctx.isAiOrRemoteActive()) {
        ctx.schedulePlayoutTailClear();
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
      if (event.code === 'SESSION_REVOKED') {
        ctx.handleSessionRevoked();
        notifyUnauthorized();
      }
      break;
    }
    case 'call_state':
    case 'dtmf_sent':
      break;
  }
}
