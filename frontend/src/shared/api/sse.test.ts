import { describe, expect, it } from 'vitest';
import { parseSseBlock } from './sse';

describe('parseSseBlock', () => {
  it('parses id, event, and multi-line data while ignoring comments', () => {
    const block = [
      ': heartbeat',
      'id: 42',
      'event: token',
      'data: {"part": 1}',
      'data: {"part": 2}',
    ].join('\n');

    expect(parseSseBlock(block)).toEqual({
      id: '42',
      event: 'token',
      data: '{"part": 1}\n{"part": 2}',
    });
  });

  it('returns null when event name or data is missing', () => {
    expect(parseSseBlock(': ping')).toBeNull();
    expect(parseSseBlock('event: done')).toBeNull();
    expect(parseSseBlock('data: {"ok":true}')).toBeNull();
  });
});
