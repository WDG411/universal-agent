// 共享层仅负责 SSE 文本帧解析与连接管理，不耦合具体业务事件协议。

import type { ApiErrorBody } from '@/protocol/api';
import { APP_CONFIG } from '@/shared/config/env';
import { ApiError } from './http';
import { authorizedFetch } from './token';

export interface SseFrame {
  id?: string;
  event: string;
  data: string;
}

export interface PostSseOptions<TReq> {
  path: string;
  body: TReq;
  signal?: AbortSignal;
  onFrame: (frame: SseFrame) => void;
}

export interface PostFormSseOptions {
  path: string;
  formData: FormData;
  signal?: AbortSignal;
  onFrame: (frame: SseFrame) => void;
}

export interface ResumeSseOptions {
  path: string;
  lastEventId?: string;
  signal?: AbortSignal;
  onFrame: (frame: SseFrame) => void;
}

// 跳过心跳注释行，解析 id / event 并拼接多行 data 字段，完整事件以空行分隔。
export function parseSseBlock(block: string): SseFrame | null {
  const lines = block.split(/\r?\n/);
  let eventId: string | undefined;
  let eventName = '';
  const dataLines: string[] = [];

  for (const line of lines) {
    if (!line || line.startsWith(':')) continue;
    if (line.startsWith('id:')) {
      const parsedId = line.slice(3).trim();
      if (parsedId) eventId = parsedId;
    } else if (line.startsWith('event:')) {
      eventName = line.slice(6).trim();
    } else if (line.startsWith('data:')) {
      dataLines.push(line.slice(5).trimStart());
    }
  }

  if (!eventName || dataLines.length === 0) return null;
  return eventId ? { id: eventId, event: eventName, data: dataLines.join('\n') } : { event: eventName, data: dataLines.join('\n') };
}

async function readSseStream(
  path: string,
  request: RequestInit,
  onFrame: (frame: SseFrame) => void,
): Promise<void> {
  const response = await authorizedFetch(`${APP_CONFIG.apiBase}${path}`, {
    ...request,
    headers: {
      Accept: 'text/event-stream',
      ...request.headers,
    },
  });

  if (!response.ok || !response.body) {
    const errBody = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;
    throw new ApiError(
      errBody?.message ?? `流式请求失败 (${response.status})`,
      response.status,
      errBody?.code ?? 'SSE_HTTP_ERROR',
    );
  }

  if (!response.headers.get('Content-Type')?.includes('text/event-stream')) {
    await response.body.cancel();
    throw new ApiError('接口未返回 SSE 事件流', response.status, 'SSE_INVALID_RESPONSE');
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder('utf-8');
  let buffer = '';
  let streamDone = false;

  try {
    while (!request.signal?.aborted) {
      const { value, done } = await reader.read();
      if (done) {
        streamDone = true;
        break;
      }
      // 保留流式解码器跨块状态，避免网络分片截断多字节 UTF-8 字符。
      buffer += decoder.decode(value, { stream: true });
      const blocks = buffer.split(/\r?\n\r?\n/);
      buffer = blocks.pop() ?? '';

      for (const block of blocks) {
        if (request.signal?.aborted) break;
        const parsed = parseSseBlock(block);
        if (parsed) onFrame(parsed);
      }
    }

    if (!request.signal?.aborted) {
      buffer += decoder.decode();
      if (buffer.trim()) {
        const parsed = parseSseBlock(buffer);
        if (parsed) onFrame(parsed);
      }
    }
  } finally {
    if (!streamDone) {
      await reader.cancel().catch(() => {});
    }
    reader.releaseLock();
  }
}

export function getSseStream(
  path: string,
  signal: AbortSignal,
  onEvent: (event: string) => void,
): Promise<void> {
  return readSseStream(path, { method: 'GET', signal }, ({ event }) => onEvent(event));
}

export function resumeSseStream({
  path,
  lastEventId,
  signal,
  onFrame,
}: ResumeSseOptions): Promise<void> {
  const headers: Record<string, string> = {};
  if (lastEventId) {
    headers['Last-Event-ID'] = lastEventId;
  }
  return readSseStream(path, { method: 'GET', headers, signal }, onFrame);
}

export function postSseStream<TReq>({
  path,
  body,
  signal,
  onFrame,
}: PostSseOptions<TReq>): Promise<void> {
  return readSseStream(
    path,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal,
    },
    onFrame,
  );
}

/** 以 multipart/form-data 发起 POST 请求并消费 SSE 事件流（不显式设置 Content-Type 以保留 boundary）。 */
export function postFormSseStream({
  path,
  formData,
  signal,
  onFrame,
}: PostFormSseOptions): Promise<void> {
  return readSseStream(
    path,
    {
      method: 'POST',
      body: formData,
      signal,
    },
    onFrame,
  );
}
