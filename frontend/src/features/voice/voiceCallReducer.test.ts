import { describe, expect, it } from 'vitest';
import {
  initialVoiceCallState,
  voiceCallReducer,
  type VoiceCallState,
} from './voiceCallReducer';

function reduceEvents(
  start: VoiceCallState,
  events: Parameters<typeof voiceCallReducer>[1][],
): VoiceCallState {
  return events.reduce(voiceCallReducer, start);
}

describe('voiceCallReducer', () => {
  it('handles soft_pause (30ms local fade-out) and resume_playback without losing reply', () => {
    const state = reduceEvents(initialVoiceCallState, [
      { type: 'CONNECT_START', voiceId: 'cosyvoice2-zh-female-warm' },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 1,
          timestamp_ms: 1000,
          type: 'session_ready',
          payload: { session_id: 'vs-1', output_sample_rate: 24000 },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 2,
          timestamp_ms: 1100,
          type: 'assistant_token',
          payload: { turn_id: 't1', text: '正在为你整理今天的安排' },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 3,
          timestamp_ms: 1200,
          type: 'soft_pause',
          payload: { turn_id: 't1', fade_out_ms: 30 },
        },
      },
    ]);

    expect(state.playbackStatus).toBe('soft_paused');
    expect(state.fadeOutMs).toBe(30);
    expect(state.activeAssistantText).toBe('正在为你整理今天的安排');

    const resumed = voiceCallReducer(state, {
      type: 'SIGNALING_EVENT',
      event: {
        seq: 4,
        timestamp_ms: 1260,
        type: 'resume_playback',
        payload: { turn_id: 't1' },
      },
    });

    expect(resumed.playbackStatus).toBe('playing');
    expect(resumed.phase).toBe('speaking');
    expect(resumed.activeAssistantText).toBe('正在为你整理今天的安排');
  });

  it('escalates to hard_cancel and commits cancelled assistant fragment', () => {
    const state = reduceEvents(initialVoiceCallState, [
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 1,
          timestamp_ms: 1000,
          type: 'assistant_token',
          payload: { turn_id: 't2', text: '第一点是' },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 2,
          timestamp_ms: 1050,
          type: 'soft_pause',
          payload: { turn_id: 't2', fade_out_ms: 30 },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 3,
          timestamp_ms: 1210,
          type: 'hard_cancel',
          payload: { turn_id: 't2', reason: 'sustained_user_speech' },
        },
      },
    ]);

    expect(state.phase).toBe('listening');
    expect(state.playbackStatus).toBe('stopped');
    expect(state.activeAssistantText).toBe('');
    expect(state.lastCancelReason).toBe('sustained_user_speech');
    expect(state.transcripts).toHaveLength(1);
    expect(state.transcripts[0]?.cancelled).toBe(true);
  });

  it('tracks partial/final transcript and computes TTFA + rolling E2E latency metrics', () => {
    const state = reduceEvents(initialVoiceCallState, [
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 1,
          timestamp_ms: 1000,
          type: 'transcript_partial',
          payload: { turn_id: 't3', text: '帮我' },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 2,
          timestamp_ms: 1120,
          type: 'transcript_final',
          payload: { turn_id: 't3', text: '帮我总结核心要点' },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 3,
          timestamp_ms: 1320,
          type: 'assistant_token',
          payload: { turn_id: 't3', text: '核心要点有三项' },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 4,
          timestamp_ms: 1620,
          type: 'turn_done',
          payload: { turn_id: 't3', ttfa_ms: 200, e2e_ms: 500 },
        },
      },
      {
        type: 'SIGNALING_EVENT',
        event: {
          seq: 5,
          timestamp_ms: 2100,
          type: 'turn_done',
          payload: { turn_id: 't4', ttfa_ms: 180, e2e_ms: 420 },
        },
      },
    ]);

    expect(state.partialTranscript).toBe('');
    expect(state.transcripts.map((t) => `${t.role}:${t.text}`)).toEqual([
      'user:帮我总结核心要点',
      'assistant:核心要点有三项',
    ]);
    expect(state.metrics).toEqual({
      lastTtfaMs: 180,
      lastE2eMs: 420,
      avgE2eMs: 460,
      turnCount: 2,
    });
  });

  it('surfaces explicit voice errors without silent fallback', () => {
    const next = voiceCallReducer(initialVoiceCallState, {
      type: 'SIGNALING_EVENT',
      event: {
        seq: 10,
        timestamp_ms: 3000,
        type: 'error',
        payload: { code: 'TTS_ENGINE_UNAVAILABLE', message: '指定克隆音色暂不可用' },
      },
    });

    expect(next.phase).toBe('error');
    expect(next.errorMessage).toContain('TTS_ENGINE_UNAVAILABLE');
  });
});
