import { describe, expect, it } from 'vitest';
import { decodeVoiceDataChannelEvent } from './voice';

const encoder = new TextEncoder();

describe('decodeVoiceDataChannelEvent', () => {
  it('decodes all 11 Proto3 oneof JSON events with seq and timestamp_ms', () => {
    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 1,
          timestamp_ms: '1734150000100',
          session_ready: { thread_id: 'th-1', session_id: 'sess-1' },
        }),
      ),
    ).toEqual({
      seq: 1,
      timestamp_ms: 1734150000100,
      type: 'session_ready',
      thread_id: 'th-1',
      session_id: 'sess-1',
    });

    expect(
      decodeVoiceDataChannelEvent(
        encoder.encode(
          JSON.stringify({
            seq: 2,
            timestamp_ms: 1734150000200,
            vad_state: { speaking: true, amplitude: 0.72 },
          }),
        ),
      ),
    ).toEqual({
      seq: 2,
      timestamp_ms: 1734150000200,
      type: 'vad_state',
      speaking: true,
      amplitude: 0.72,
    });

    // Proto3 JSON omits false boolean defaults: empty vad_state decodes as speaking: false
    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 3,
          timestamp_ms: 1734150000300,
          vad_state: {},
        }),
      ),
    ).toEqual({
      seq: 3,
      timestamp_ms: 1734150000300,
      type: 'vad_state',
      speaking: false,
      amplitude: undefined,
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 4,
          timestamp_ms: 1734150000400,
          turn_start: { turn_id: 'turn-1' },
        }),
      ),
    ).toEqual({
      seq: 4,
      timestamp_ms: 1734150000400,
      type: 'turn_start',
      turn_id: 'turn-1',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 5,
          timestamp_ms: 1734150000500,
          transcript_partial: { turn_id: 'turn-1', text: '  你好 ' },
        }),
      ),
    ).toEqual({
      seq: 5,
      timestamp_ms: 1734150000500,
      type: 'transcript_partial',
      turn_id: 'turn-1',
      text: '你好',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 6,
          timestamp_ms: 1734150000600,
          transcript_final: { turn_id: 'turn-1', text: '你好世界' },
        }),
      ),
    ).toEqual({
      seq: 6,
      timestamp_ms: 1734150000600,
      type: 'transcript_final',
      turn_id: 'turn-1',
      text: '你好世界',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 7,
          timestamp_ms: 1734150000700,
          assistant_token: { turn_id: 'turn-1', message_id: 'msg-1', content: '你好，' },
        }),
      ),
    ).toEqual({
      seq: 7,
      timestamp_ms: 1734150000700,
      type: 'assistant_token',
      turn_id: 'turn-1',
      message_id: 'msg-1',
      content: '你好，',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 8,
          timestamp_ms: 1734150000800,
          soft_pause: { turn_id: 'turn-1', reason: '检测到插话' },
        }),
      ),
    ).toEqual({
      seq: 8,
      timestamp_ms: 1734150000800,
      type: 'soft_pause',
      turn_id: 'turn-1',
      reason: '检测到插话',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 9,
          timestamp_ms: 1734150000900,
          resume_playback: { turn_id: 'turn-1', reason: 'backchannel' },
        }),
      ),
    ).toEqual({
      seq: 9,
      timestamp_ms: 1734150000900,
      type: 'resume_playback',
      turn_id: 'turn-1',
      reason: 'backchannel',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 10,
          timestamp_ms: 1734150001000,
          hard_cancel: { turn_id: 'turn-1', reason: 'user_interrupt' },
        }),
      ),
    ).toEqual({
      seq: 10,
      timestamp_ms: 1734150001000,
      type: 'hard_cancel',
      turn_id: 'turn-1',
      reason: 'user_interrupt',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 11,
          timestamp_ms: 1734150001100,
          turn_done: { turn_id: 'turn-1', status: 'completed' },
        }),
      ),
    ).toEqual({
      seq: 11,
      timestamp_ms: 1734150001100,
      type: 'turn_done',
      turn_id: 'turn-1',
      status: 'completed',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 12,
          timestamp_ms: 1734150001200,
          error: { turn_id: 'turn-1', code: 'TTS_FAILED', message: '合成失败' },
        }),
      ),
    ).toEqual({
      seq: 12,
      timestamp_ms: 1734150001200,
      type: 'error',
      turn_id: 'turn-1',
      code: 'TTS_FAILED',
      message: '合成失败',
    });
  });

  it('remains compatible with flat { type } payloads and prefers oneof when present', () => {
    expect(
      decodeVoiceDataChannelEvent(JSON.stringify({ type: 'transcript', turn_id: 't1', text: '测试' })),
    ).toEqual({
      type: 'transcript_final',
      turn_id: 't1',
      text: '测试',
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({ type: 'token', turn_id: 't1', message_id: 'm1', content: 'hi' }),
      ),
    ).toEqual({
      type: 'assistant_token',
      turn_id: 't1',
      message_id: 'm1',
      content: 'hi',
    });

    expect(
      decodeVoiceDataChannelEvent(JSON.stringify({ type: 'audio_abort', turn_id: 't1', reason: 'barge_in' })),
    ).toEqual({
      type: 'hard_cancel',
      turn_id: 't1',
      reason: 'barge_in',
    });

    expect(
      decodeVoiceDataChannelEvent(JSON.stringify({ type: 'done', turn_id: 't1', status: 'ok' })),
    ).toEqual({
      type: 'turn_done',
      turn_id: 't1',
      status: 'ok',
    });

    // Oneof key takes precedence over flat type
    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          type: 'done',
          soft_pause: { turn_id: 't2', reason: 'vad' },
        }),
      ),
    ).toEqual({
      type: 'soft_pause',
      turn_id: 't2',
      reason: 'vad',
    });
  });

  it('returns null for malformed JSON, unknown types, or invalid field values', () => {
    expect(decodeVoiceDataChannelEvent('{bad json')).toBeNull();
    expect(decodeVoiceDataChannelEvent('[]')).toBeNull();
    expect(decodeVoiceDataChannelEvent('null')).toBeNull();
    expect(decodeVoiceDataChannelEvent(JSON.stringify({ type: 'unknown_event' }))).toBeNull();
    expect(decodeVoiceDataChannelEvent(JSON.stringify({ transcript_final: { text: '   ' } }))).toBeNull();
    expect(decodeVoiceDataChannelEvent(JSON.stringify({ assistant_token: { content: '' } }))).toBeNull();
    expect(decodeVoiceDataChannelEvent(JSON.stringify({ type: 'vad_state', speaking: 'yes' }))).toBeNull();
    expect(decodeVoiceDataChannelEvent(JSON.stringify({ vad_state: { speaking: 1 } }))).toBeNull();
  });

  it('decodes extended telemetry fields from voice-media proto3 payloads', () => {
    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 20,
          timestamp_ms: 1734150002000,
          session_ready: { session_id: 's-2', output_sample_rate: 24000 },
        }),
      ),
    ).toEqual({
      seq: 20,
      timestamp_ms: 1734150002000,
      type: 'session_ready',
      thread_id: undefined,
      session_id: 's-2',
      output_sample_rate: 24000,
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 21,
          timestamp_ms: 1734150002100,
          vad_state: { speaking: true, amplitude: 0.45, turn_complete_prob: 0.82 },
        }),
      ),
    ).toEqual({
      seq: 21,
      timestamp_ms: 1734150002100,
      type: 'vad_state',
      speaking: true,
      amplitude: 0.45,
      turn_complete_prob: 0.82,
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 22,
          timestamp_ms: 1734150002200,
          soft_pause: { turn_id: 't-3', fade_out_ms: 30 },
        }),
      ),
    ).toEqual({
      seq: 22,
      timestamp_ms: 1734150002200,
      type: 'soft_pause',
      turn_id: 't-3',
      reason: undefined,
      fade_out_ms: 30,
    });

    expect(
      decodeVoiceDataChannelEvent(
        JSON.stringify({
          seq: 23,
          timestamp_ms: 1734150002300,
          turn_done: { turn_id: 't-3', ttfa_ms: 210, e2e_ms: 1450 },
        }),
      ),
    ).toEqual({
      seq: 23,
      timestamp_ms: 1734150002300,
      type: 'turn_done',
      turn_id: 't-3',
      status: undefined,
      ttfa_ms: 210,
      e2e_ms: 1450,
    });
  });
});
