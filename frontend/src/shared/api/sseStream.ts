import { buildRequestHeaders, HttpError } from './http';

export interface SseFrame {
  id: string | null;
  event: string;
  data: string;
  retry?: number;
}

export interface SseStreamOptions {
  method?: 'GET' | 'POST';
  body?: unknown;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  initialLastEventId?: string | null;
  maxRetries?: number;
  initialBackoffMs?: number;
  maxBackoffMs?: number;
  skipAuth?: boolean;
  fetchImpl?: typeof fetch;
  sleepImpl?: (ms: number, signal?: AbortSignal) => Promise<void>;
  onEvent: (frame: SseFrame) => void;
  onReconnect?: (attempt: number, lastEventId: string | null, delayMs: number) => void;
}

export class SseStreamError extends Error {
  readonly code: string;
  readonly lastEventId: string | null;

  constructor(code: string, message: string, lastEventId: string | null) {
    super(message);
    this.name = 'SseStreamError';
    this.code = code;
    this.lastEventId = lastEventId;
  }
}

export function defaultSleep(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) {
    return Promise.reject(new DOMException('Aborted', 'AbortError'));
  }
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(timer);
      reject(new DOMException('Aborted', 'AbortError'));
    };
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

export function computeBackoffMs(
  attempt: number,
  initialBackoffMs: number,
  maxBackoffMs: number,
): number {
  const exponent = Math.max(0, attempt - 1);
  return Math.min(maxBackoffMs, initialBackoffMs * 2 ** exponent);
}

export function parseSseBlock(block: string): SseFrame | null {
  const lines = block.split(/\r?\n/);
  let id: string | null = null;
  let event = 'message';
  let retry: number | undefined;
  const dataLines: string[] = [];

  for (const line of lines) {
    if (!line || line.startsWith(':')) {
      continue;
    }
    const colonIdx = line.indexOf(':');
    const field = colonIdx === -1 ? line : line.slice(0, colonIdx);
    const rawValue = colonIdx === -1 ? '' : line.slice(colonIdx + 1);
    const value = rawValue.startsWith(' ') ? rawValue.slice(1) : rawValue;

    switch (field) {
      case 'id':
        if (!value.includes('\0')) {
          id = value;
        }
        break;
      case 'event':
        if (value) {
          event = value;
        }
        break;
      case 'data':
        dataLines.push(value);
        break;
      case 'retry': {
        const parsed = Number.parseInt(value, 10);
        if (Number.isFinite(parsed) && parsed >= 0) {
          retry = parsed;
        }
        break;
      }
      default:
        break;
    }
  }

  if (dataLines.length === 0 && id === null && retry === undefined) {
    return null;
  }

  return {
    id,
    event,
    data: dataLines.join('\n'),
    retry,
  };
}

function isAbortError(err: unknown): boolean {
  return err instanceof Error && err.name === 'AbortError';
}

function isRetryableStatus(status: number): boolean {
  return status === 408 || status === 429 || status >= 500;
}

export async function readSseStream(
  url: string,
  options: SseStreamOptions,
): Promise<{ lastEventId: string | null }> {
  const {
    method = 'POST',
    body,
    headers: customHeaders,
    signal,
    initialLastEventId = null,
    maxRetries = 4,
    initialBackoffMs = 300,
    maxBackoffMs = 5_000,
    skipAuth = false,
    fetchImpl = globalThis.fetch,
    sleepImpl = defaultSleep,
    onEvent,
    onReconnect,
  } = options;

  let lastEventId: string | null = initialLastEventId;
  let retryOverrideMs: number | null = null;
  let attempt = 0;

  while (true) {
    if (signal?.aborted) {
      return { lastEventId };
    }

    try {
      const hasJsonBody = body !== undefined && typeof body !== 'string';
      const headers = await buildRequestHeaders(
        { headers: customHeaders, skipAuth },
        hasJsonBody,
      );
      headers.set('Accept', 'text/event-stream');
      if (lastEventId) {
        headers.set('Last-Event-ID', lastEventId);
      }

      const response = await fetchImpl(url, {
        method,
        headers,
        body:
          body === undefined
            ? undefined
            : typeof body === 'string'
              ? body
              : JSON.stringify(body),
        signal,
      });

      if (!response.ok) {
        if (!isRetryableStatus(response.status)) {
          throw new HttpError(
            response.status,
            `SSE_HTTP_${response.status}`,
            `流式连接失败 (${response.status})`,
          );
        }
        throw new SseStreamError(
          'SSE_RETRYABLE_STATUS',
          `流式连接暂时不可用 (${response.status})`,
          lastEventId,
        );
      }

      if (!response.body) {
        throw new SseStreamError('SSE_EMPTY_BODY', '服务端未返回可读流', lastEventId);
      }

      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let buffer = '';
      attempt = 0;

      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) {
            break;
          }
          buffer += decoder.decode(value, { stream: true });
          const normalized = buffer.replace(/\r\n/g, '\n');
          const parts = normalized.split('\n\n');
          buffer = parts.pop() ?? '';

          for (const part of parts) {
            const frame = parseSseBlock(part);
            if (!frame) {
              continue;
            }
            if (frame.id !== null) {
              lastEventId = frame.id;
            }
            if (frame.retry !== undefined) {
              retryOverrideMs = frame.retry;
            }
            if (frame.data.length > 0) {
              onEvent(frame);
            }
          }
        }

        const trailing = buffer.trim();
        if (trailing) {
          const frame = parseSseBlock(trailing);
          if (frame) {
            if (frame.id !== null) {
              lastEventId = frame.id;
            }
            if (frame.data.length > 0) {
              onEvent(frame);
            }
          }
        }
      } finally {
        reader.releaseLock();
      }

      return { lastEventId };
    } catch (err) {
      if (signal?.aborted || isAbortError(err)) {
        return { lastEventId };
      }
      if (err instanceof HttpError) {
        throw err;
      }

      attempt += 1;
      if (attempt > maxRetries) {
        throw new SseStreamError(
          'SSE_MAX_RETRIES_EXCEEDED',
          err instanceof Error ? err.message : '流式连接多次重试失败',
          lastEventId,
        );
      }

      const delayMs =
        retryOverrideMs ?? computeBackoffMs(attempt, initialBackoffMs, maxBackoffMs);
      onReconnect?.(attempt, lastEventId, delayMs);
      await sleepImpl(delayMs, signal);
    }
  }
}
