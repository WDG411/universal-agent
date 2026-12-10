import { describe, expect, it } from 'vitest';
import { decodeVoiceSseEvent } from './voice';

describe('decodeVoiceSseEvent', () => {
  it('decodes transcript events and rejects blank text', () => {
    expect(decodeVoiceSseEvent('transcript', JSON.stringify({ text: '你好世界' }))).toEqual({
      event: 'transcript',
      data: { text: '你好世界' },
    });
    expect(decodeVoiceSseEvent('transcript', JSON.stringify({ text: '   ' }))).toBeNull();
    expect(decodeVoiceSseEvent('transcript', JSON.stringify({ text: 123 }))).toBeNull();
  });

  it('decodes audio_chunk with explicit or default media_type and optional seq', () => {
    expect(
      decodeVoiceSseEvent(
        'audio_chunk',
        JSON.stringify({ seq: 2, media_type: 'audio/wav', audio_b64: 'UklGRg==' }),
      ),
    ).toEqual({
      event: 'audio_chunk',
      data: { seq: 2, media_type: 'audio/wav', audio_b64: 'UklGRg==' },
    });

    expect(
      decodeVoiceSseEvent('audio_chunk', JSON.stringify({ audio_b64: 'AAAA' })),
    ).toEqual({
      event: 'audio_chunk',
      data: { seq: undefined, media_type: 'audio/mpeg', audio_b64: 'AAAA' },
    });

    expect(decodeVoiceSseEvent('audio_chunk', JSON.stringify({ media_type: 'audio/mpeg' }))).toBeNull();
  });

  it('decodes audio_abort with empty payload or reason', () => {
    expect(decodeVoiceSseEvent('audio_abort', '{}')).toEqual({
      event: 'audio_abort',
      data: { reason: undefined },
    });
    expect(decodeVoiceSseEvent('audio_abort', JSON.stringify({ reason: 'compliance_violation' }))).toEqual({
      event: 'audio_abort',
      data: { reason: 'compliance_violation' },
    });
  });

  it('decodes audio_error and rejects missing message', () => {
    expect(
      decodeVoiceSseEvent('audio_error', JSON.stringify({ seq: 1, message: '语音合成失败' })),
    ).toEqual({
      event: 'audio_error',
      data: { seq: 1, message: '语音合成失败' },
    });
    expect(decodeVoiceSseEvent('audio_error', JSON.stringify({ seq: 1 }))).toBeNull();
  });

  it('returns null for unknown events, malformed JSON, or non-object payloads', () => {
    expect(decodeVoiceSseEvent('token', JSON.stringify({ content: 'hi' }))).toBeNull();
    expect(decodeVoiceSseEvent('transcript', '{bad json')).toBeNull();
    expect(decodeVoiceSseEvent('transcript', '[]')).toBeNull();
    expect(decodeVoiceSseEvent('audio_abort', 'null')).toBeNull();
  });
});
