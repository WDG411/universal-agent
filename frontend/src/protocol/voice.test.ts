import { describe, expect, it } from 'vitest';
import {
  decodeVoiceSignalingEvent,
  VOICE_SIGNALING_EVENT_TYPES,
  VoiceSignalingDecodeError,
} from './voice';

describe('decodeVoiceSignalingEvent', () => {
  it('decodes all 10 proto oneof payloads in explicit type+payload JSON format', () => {
    const samples: Array<Record<string, unknown>> = [
      { seq: 1, timestamp_ms: 1000, type: 'session_ready', payload: { session_id: 's1', output_sample_rate: 24000 } },
      { seq: 2, timestamp_ms: 1020, type: 'vad_state', payload: { speaking: true, amplitude: 0.65, turn_complete_prob: 0.12 } },
      { seq: 3, timestamp_ms: 1040, type: 'transcript_partial', payload: { turn_id: 't1', text: '你好' } },
      { seq: 4, timestamp_ms: 1080, type: 'transcript_final', payload: { turn_id: 't1', text: '你好，帮我查一下日程' } },
      { seq: 5, timestamp_ms: 1120, type: 'soft_pause', payload: { turn_id: 't1', fade_out_ms: 30 } },
      { seq: 6, timestamp_ms: 1160, type: 'resume_playback', payload: { turn_id: 't1' } },
      { seq: 7, timestamp_ms: 1200, type: 'hard_cancel', payload: { turn_id: 't1', reason: 'user_barge_in' } },
      { seq: 8, timestamp_ms: 1240, type: 'assistant_token', payload: { turn_id: 't2', text: '好的，' } },
      { seq: 9, timestamp_ms: 1400, type: 'turn_done', payload: { turn_id: 't2', ttfa_ms: 210, e2e_ms: 480 } },
      { seq: 10, timestamp_ms: 1500, type: 'error', payload: { code: 'TTS_UNAVAILABLE', message: '语音合成服务暂不可用' } },
    ];

    const decodedTypes = samples.map((sample) => decodeVoiceSignalingEvent(sample).type);
    expect(decodedTypes).toEqual(expect.arrayContaining([...VOICE_SIGNALING_EVENT_TYPES]));
    expect(decodedTypes).toHaveLength(VOICE_SIGNALING_EVENT_TYPES.length);
  });

  it('decodes protobuf-json oneof Uint8Array frames from LiveKit DataChannel', () => {
    const raw = new TextEncoder().encode(
      JSON.stringify({
        seq: 42,
        timestamp_ms: 1765500000000,
        soft_pause: { turn_id: 'turn-9', fade_out_ms: 30 },
      }),
    );

    const event = decodeVoiceSignalingEvent(raw);
    expect(event).toEqual({
      seq: 42,
      timestamp_ms: 1765500000000,
      type: 'soft_pause',
      payload: { turn_id: 'turn-9', fade_out_ms: 30 },
    });
  });

  it('rejects unknown event types and malformed payloads fail-closed', () => {
    expect(() =>
      decodeVoiceSignalingEvent({ seq: 1, timestamp_ms: 1, type: 'unknown_event', payload: {} }),
    ).toThrow(VoiceSignalingDecodeError);

    expect(() =>
      decodeVoiceSignalingEvent({ seq: 1, timestamp_ms: 1, soft_pause: { turn_id: 't1' } }),
    ).toThrow(VoiceSignalingDecodeError);

    expect(() => decodeVoiceSignalingEvent('not-json')).toThrow(VoiceSignalingDecodeError);
    expect(() => decodeVoiceSignalingEvent(null)).toThrow(VoiceSignalingDecodeError);
  });
});
