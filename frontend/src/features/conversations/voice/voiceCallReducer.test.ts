import { describe, expect, it } from 'vitest';
import {
  initialVoiceCallState,
  voiceCallReducer,
  type VoiceCallState,
} from './voiceCallReducer';

function activeCallState(overrides?: Partial<VoiceCallState>): VoiceCallState {
  let state = voiceCallReducer(initialVoiceCallState, {
    type: 'START_CONNECTING',
    transport: 'ws',
  });
  state = voiceCallReducer(state, {
    type: 'SET_CONNECTION_PHASE',
    connectionPhase: 'active',
  });
  return { ...state, ...overrides };
}

describe('voiceCallReducer', () => {
  it('transitions from off -> connecting -> listening -> thinking -> speaking -> listening', () => {
    expect(initialVoiceCallState.phase).toBe('off');

    let state = voiceCallReducer(initialVoiceCallState, {
      type: 'START_CONNECTING',
      transport: 'webrtc',
    });
    expect(state.phase).toBe('connecting');
    expect(state.transport).toBe('webrtc');

    state = voiceCallReducer(state, { type: 'SET_CONNECTION_PHASE', connectionPhase: 'active' });
    expect(state.phase).toBe('listening');

    state = voiceCallReducer(state, { type: 'SET_AI_STREAMING', streaming: true });
    expect(state.phase).toBe('thinking');

    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: true });
    expect(state.phase).toBe('speaking');

    state = voiceCallReducer(state, { type: 'SET_AI_STREAMING', streaming: false });
    expect(state.phase).toBe('speaking');

    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: false });
    expect(state.phase).toBe('listening');
  });

  it('handles barge-in checking only while AI is active and resets on interrupt', () => {
    let state = activeCallState();
    // Ignored when AI is idle
    state = voiceCallReducer(state, { type: 'SET_CHECKING_BARGE_IN', checking: true });
    expect(state.checkingBargeIn).toBe(false);
    expect(state.phase).toBe('listening');

    // Active when AI is speaking
    state = voiceCallReducer(state, { type: 'SET_AI_PLAYING', playing: true });
    state = voiceCallReducer(state, { type: 'SET_CHECKING_BARGE_IN', checking: true });
    expect(state.phase).toBe('checking_barge_in');

    // Interrupt clears streaming, playing, and barge-in check
    state = voiceCallReducer(state, { type: 'INTERRUPT' });
    expect(state.aiStreaming).toBe(false);
    expect(state.aiPlaying).toBe(false);
    expect(state.checkingBargeIn).toBe(false);
    expect(state.phase).toBe('listening');
  });

  it('handles mute/unmute precedence and suppresses userSpeaking while muted', () => {
    let state = activeCallState();
    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    expect(state.userSpeaking).toBe(true);

    state = voiceCallReducer(state, { type: 'TOGGLE_MUTE' });
    expect(state.muted).toBe(true);
    expect(state.userSpeaking).toBe(false);
    expect(state.phase).toBe('muted');

    // Speaking updates are ignored while muted
    state = voiceCallReducer(state, { type: 'SET_USER_SPEAKING', speaking: true });
    expect(state.userSpeaking).toBe(false);

    // Unmute returns to listening
    state = voiceCallReducer(state, { type: 'SET_MUTED', muted: false });
    expect(state.muted).toBe(false);
    expect(state.phase).toBe('listening');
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

    // Reconnecting clears previous error and captions
    state = voiceCallReducer(state, { type: 'START_CONNECTING', transport: 'webrtc' });
    expect(state.phase).toBe('connecting');
    expect(state.error).toBeUndefined();
    expect(state.lastTranscript).toBe('');
    expect(state.assistantCaption).toBe('');
  });
});
