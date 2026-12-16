import { describe, expect, it } from 'vitest';
import {
  initialVoiceCallState,
  voiceCallReducer,
  type VoiceCallState,
} from './voiceCallReducer';

function activeCallState(overrides?: Partial<VoiceCallState>): VoiceCallState {
  let state = voiceCallReducer(initialVoiceCallState, {
    type: 'START_CONNECTING',
    transport: 'webrtc',
  });
  state = voiceCallReducer(state, {
    type: 'SET_CONNECTION_PHASE',
    connectionPhase: 'active',
  });
  return { ...state, ...overrides };
}

describe('voiceCallReducer', () => {
  it('defaults to webrtc transport and transitions across all 9 FSM phases', () => {
    expect(initialVoiceCallState.phase).toBe('off');
    expect(initialVoiceCallState.transport).toBe('webrtc');

    let state = voiceCallReducer(initialVoiceCallState, {
      type: 'START_CONNECTING',
      transport: 'webrtc',
    });
    expect(state.phase).toBe('connecting');

    state = voiceCallReducer(state, { type: 'SET_CONNECTION_PHASE', connectionPhase: 'active' });
    expect(state.phase).toBe('listening_idle');

    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    expect(state.phase).toBe('listening_active');

    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: false });
    expect(state.phase).toBe('listening_idle');

    state = voiceCallReducer(state, { type: 'SET_AI_STREAMING', streaming: true });
    expect(state.phase).toBe('thinking');

    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: true });
    expect(state.phase).toBe('speaking');

    state = voiceCallReducer(state, { type: 'SOFT_PAUSE', hint: '语义检测中' });
    expect(state.phase).toBe('checking_barge_in');
    expect(state.bargeInHint).toBe('语义检测中');

    state = voiceCallReducer(state, { type: 'RESUME_PLAYBACK' });
    expect(state.phase).toBe('speaking');
    expect(state.bargeInHint).toBeUndefined();

    state = voiceCallReducer(state, { type: 'SET_AI_STREAMING', streaming: false });
    expect(state.phase).toBe('speaking');

    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: false });
    expect(state.phase).toBe('listening_idle');
  });

  it('guards SOFT_PAUSE to active AI and RESUME_PLAYBACK to checking_barge_in', () => {
    let state = activeCallState();
    // Ignored when AI is idle
    const afterIdleSoftPause = voiceCallReducer(state, { type: 'SOFT_PAUSE', hint: 'ignored' });
    expect(afterIdleSoftPause).toBe(state);
    expect(afterIdleSoftPause.phase).toBe('listening_idle');

    // RESUME_PLAYBACK ignored outside checking_barge_in
    const afterIdleResume = voiceCallReducer(state, { type: 'RESUME_PLAYBACK' });
    expect(afterIdleResume).toBe(state);

    // Allowed while AI is speaking
    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: true });
    state = voiceCallReducer(state, { type: 'SOFT_PAUSE', hint: '检测到人声' });
    expect(state.phase).toBe('checking_barge_in');

    // Interrupt clears streaming, playing, barge-in check, and hint
    state = voiceCallReducer(state, { type: 'INTERRUPT' });
    expect(state.aiStreaming).toBe(false);
    expect(state.aiPlaying).toBe(false);
    expect(state.checkingBargeIn).toBe(false);
    expect(state.bargeInHint).toBeUndefined();
    expect(state.phase).toBe('listening_idle');
  });

  it('handles RECONNECTING and RECONNECTED guards and clears active media flags', () => {
    // Ignored when off
    expect(voiceCallReducer(initialVoiceCallState, { type: 'RECONNECTING' })).toBe(
      initialVoiceCallState,
    );

    let state = activeCallState();
    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    state = voiceCallReducer(state, { type: 'SET_AI_STREAMING', streaming: true });
    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: true });
    state = voiceCallReducer(state, { type: 'SOFT_PAUSE', hint: '检测中' });
    expect(state.phase).toBe('checking_barge_in');

    // RECONNECTED ignored when not reconnecting
    expect(voiceCallReducer(state, { type: 'RECONNECTED' })).toBe(state);

    // RECONNECTING clears aiStreaming, aiPlaying, checkingBargeIn, userSpeaking
    state = voiceCallReducer(state, { type: 'RECONNECTING' });
    expect(state.phase).toBe('reconnecting');
    expect(state.connectionPhase).toBe('reconnecting');
    expect(state.aiStreaming).toBe(false);
    expect(state.aiPlaying).toBe(false);
    expect(state.checkingBargeIn).toBe(false);
    expect(state.userSpeaking).toBe(false);
    expect(state.bargeInHint).toBeUndefined();

    // RECONNECTED restores active listening_idle
    state = voiceCallReducer(state, { type: 'RECONNECTED' });
    expect(state.phase).toBe('listening_idle');
    expect(state.connectionPhase).toBe('active');
  });

  it('handles mute/unmute precedence and suppresses userSpeaking while muted', () => {
    let state = activeCallState();
    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    expect(state.userSpeaking).toBe(true);
    expect(state.phase).toBe('listening_active');

    state = voiceCallReducer(state, { type: 'SET_MUTED', muted: true });
    expect(state.muted).toBe(true);
    expect(state.userSpeaking).toBe(false);
    expect(state.phase).toBe('muted');

    // Speaking updates are ignored while muted
    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    expect(state.userSpeaking).toBe(false);
    expect(state.phase).toBe('muted');

    // Unmute returns to listening_idle
    state = voiceCallReducer(state, { type: 'SET_MUTED', muted: false });
    expect(state.muted).toBe(false);
    expect(state.phase).toBe('listening_idle');
  });

  it('manages captions, errors, and full reset on HANG_UP / START_CONNECTING', () => {
    let state = activeCallState();
    state = voiceCallReducer(state, { type: 'SET_TRANSCRIPT', text: '你好' });
    state = voiceCallReducer(state, { type: 'APPEND_ASSISTANT_CAPTION', chunk: '你好，' });
    state = voiceCallReducer(state, { type: 'APPEND_ASSISTANT_CAPTION', chunk: '请问有什么可以帮您？' });
    expect(state.lastTranscript).toBe('你好');
    expect(state.assistantCaption).toBe('你好，请问有什么可以帮您？');

    state = voiceCallReducer(state, { type: 'SET_ERROR', error: '网络波动' });
    expect(state.error).toBe('网络波动');

    state = voiceCallReducer(state, { type: 'HANG_UP', error: '语音设置已变化' });
    expect(state.phase).toBe('off');
    expect(state.connectionPhase).toBe('off');
    expect(state.muted).toBe(false);
    expect(state.error).toBe('语音设置已变化');

    // Restarting clears previous error and captions
    state = voiceCallReducer(state, { type: 'START_CONNECTING', transport: 'webrtc' });
    expect(state.phase).toBe('connecting');
    expect(state.error).toBeUndefined();
    expect(state.lastTranscript).toBe('');
    expect(state.assistantCaption).toBe('');
  });

  it('tracks connection quality, autoplay block, turn metrics, and interrupt hints aligned with Android', () => {
    let state = activeCallState();
    state = voiceCallReducer(state, { type: 'SET_CONNECTION_QUALITY', quality: 'poor' });
    state = voiceCallReducer(state, { type: 'SET_AUDIO_PLAYBACK_BLOCKED', blocked: true });
    state = voiceCallReducer(state, { type: 'SET_TURN_METRICS', ttfaMs: 180, e2eMs: 1240 });
    expect(state.connectionQuality).toBe('poor');
    expect(state.audioPlaybackBlocked).toBe(true);
    expect(state.lastTtfaMs).toBe(180);
    expect(state.lastE2eMs).toBe(1240);

    // SOFT_PAUSE provides default hint when reason is omitted, RESUME_PLAYBACK restores speaking
    state = voiceCallReducer(state, { type: 'SET_AI_STREAMING', streaming: true });
    state = voiceCallReducer(state, { type: 'SOFT_PAUSE' });
    expect(state.phase).toBe('checking_barge_in');
    expect(state.bargeInHint).toBe('已暂停播报');

    state = voiceCallReducer(state, { type: 'RESUME_PLAYBACK' });
    expect(state.phase).toBe('speaking');
    expect(state.aiPlaying).toBe(true);
    expect(state.bargeInHint).toBeUndefined();

    // INTERRUPT clears userSpeaking and preserves explicit hint
    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    state = voiceCallReducer(state, { type: 'INTERRUPT', hint: '已打断' });
    expect(state.userSpeaking).toBe(false);
    expect(state.aiPlaying).toBe(false);
    expect(state.bargeInHint).toBe('已打断');

    // HANG_UP resets quality, playback block, and metrics
    state = voiceCallReducer(state, { type: 'HANG_UP' });
    expect(state.connectionQuality).toBeUndefined();
    expect(state.audioPlaybackBlocked).toBe(false);
    expect(state.lastTtfaMs).toBeUndefined();
    expect(state.lastE2eMs).toBeUndefined();
  });
});
