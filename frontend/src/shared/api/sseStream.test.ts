import { describe, expect, it, vi } from 'vitest';
import {
  computeBackoffMs,
  parseSseBlock,
  readSseStream,
  SseStreamError,
  type SseFrame,
} from './sseStream';

function makeStreamResponse(chunks: string[], failAfterChunkIndex?: number): Response {
  const encoder = new TextEncoder();
  let index = 0;
  const stream = new ReadableStream<Uint8Array>({
    pull(controller) {
      if (failAfterChunkIndex !== undefined && index === failAfterChunkIndex) {
        controller.error(new Error('network drop'));
        return;
      }
      if (index >= chunks.length) {
        controller.close();
        return;
      }
      controller.enqueue(encoder.encode(chunks[index]));
      index += 1;
    },
  });
  return new Response(stream, {
    status: 200,
    headers: { 'Content-Type': 'text/event-stream' },
  });
}

describe('sseStream', () => {
  it('parses multi-line SSE frames with event, id, retry, and data', () => {
    const frame = parseSseBlock('id: 1700000001-0\nevent: delta\nretry: 1200\ndata: line1\ndata: line2');
    expect(frame).toEqual({
      id: '1700000001-0',
      event: 'delta',
      retry: 1200,
      data: 'line1\nline2',
    });
  });

  it('computes capped exponential backoff', () => {
    expect(computeBackoffMs(1, 200, 1000)).toBe(200);
    expect(computeBackoffMs(2, 200, 1000)).toBe(400);
    expect(computeBackoffMs(3, 200, 1000)).toBe(800);
    expect(computeBackoffMs(4, 200, 1000)).toBe(1000);
  });

  it('resumes stream with Redis Streams Last-Event-ID after mid-stream disconnect', async () => {
    const received: SseFrame[] = [];
    const seenLastEventIds: Array<string | null> = [];
    const backoffDelays: number[] = [];

    let callCount = 0;
    const fetchMock: typeof fetch = vi.fn(async (_input, init) => {
      callCount += 1;
      const headers = new Headers(init?.headers);
      seenLastEventIds.push(headers.get('Last-Event-ID'));

      if (callCount === 1) {
        return makeStreamResponse(
          ['id: 1700001-0\nevent: delta\ndata: {"text":"你好"}\n\n', 'will-drop'],
          1,
        );
      }
      return makeStreamResponse([
        'id: 1700002-0\nevent: delta\ndata: {"text":"，世界"}\n\n',
        'id: 1700003-0\nevent: run_completed\ndata: {"run_id":"r1"}\n\n',
      ]);
    });

    const result = await readSseStream('/api/v2/conversations/c1/messages:stream', {
      body: { content: 'hi' },
      fetchImpl: fetchMock,
      initialBackoffMs: 100,
      maxBackoffMs: 1000,
      sleepImpl: async (ms) => {
        backoffDelays.push(ms);
      },
      onEvent: (frame) => received.push(frame),
    });

    expect(callCount).toBe(2);
    expect(seenLastEventIds).toEqual([null, '1700001-0']);
    expect(backoffDelays).toEqual([100]);
    expect(received.map((f) => f.id)).toEqual(['1700001-0', '1700002-0', '1700003-0']);
    expect(result.lastEventId).toBe('1700003-0');
  });

  it('throws SseStreamError after exhausting maxRetries on 503', async () => {
    const fetchMock: typeof fetch = vi.fn(async () => new Response('unavailable', { status: 503 }));
    const delays: number[] = [];

    await expect(
      readSseStream('/api/v2/stream', {
        fetchImpl: fetchMock,
        maxRetries: 2,
        initialBackoffMs: 50,
        maxBackoffMs: 500,
        sleepImpl: async (ms) => {
          delays.push(ms);
        },
        onEvent: () => {},
      }),
    ).rejects.toThrow(SseStreamError);

    expect(delays).toEqual([50, 100]);
  });
});
