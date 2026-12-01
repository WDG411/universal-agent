// 用 fetch 解析 SSE 文本帧，支持 Bearer、GET/POST 和 AbortSignal。

import type { ApiErrorBody } from '@/protocol/api';
import type { AgentSseEvent } from '@/protocol/events';
import { APP_CONFIG } from '@/shared/config/env';
import { ApiError } from './http';
import { getAccessToken, notifyUnauthorized } from './token';

export interface PostSseOptions<TReq> {
  path: string;
  body: TReq;
  signal?: AbortSignal;
  onEvent: (event: AgentSseEvent) => void;
}

const KNOWN_EVENTS = new Set<AgentSseEvent['event']>([
  'run_start',
  'thread_title',
  'node_start',
  'node_end',
  'token',
  'answer',
  'progress',
  'message_remove',
  'tool_call',
  'tool_result',
  'interrupt',
  'state_update',
  'error',
  'done',
]);

// 跳过心跳，拼接多行 data 字段，完整事件以空行分隔。
function parseSseBlock(block: string): { event: string; data: string } | null {
  const lines = block.split(/\r?\n/);
  let eventName = '';
  const dataLines: string[] = [];

  for (const line of lines) {
    if (!line || line.startsWith(':')) {
      continue;
    }
    if (line.startsWith('event:')) {
      eventName = line.slice(6).trim();
    } else if (line.startsWith('data:')) {
      dataLines.push(line.slice(5).trimStart());
    }
  }

  if (!eventName || dataLines.length === 0) {
    return null;
  }
  return { event: eventName, data: dataLines.join('\n') };
}

// 先核验 HTTP 状态和内容类型，再从响应体读取连续字节。
async function readSseStream(
  path: string,
  request: RequestInit,
  onFrame: (frame: { event: string; data: string }) => void,
): Promise<void> {
  const token = getAccessToken();
  const response = await fetch(`${APP_CONFIG.apiBase}${path}`, {
    ...request,
    headers: {
      Accept: 'text/event-stream',
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
      ...request.headers,
    },
  });

  if (!response.ok || !response.body) {
    const errBody = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;
    if (response.status === 401) {
      notifyUnauthorized();
    }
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

  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) {
        break;
      }
      // 保留解码器跨块状态，避免网络边界截断一个 UTF-8 字符。
      buffer += decoder.decode(value, { stream: true });
      const blocks = buffer.split(/\r?\n\r?\n/);
      buffer = blocks.pop() ?? '';

      for (const block of blocks) {
        const parsed = parseSseBlock(block);
        if (parsed) {
          onFrame(parsed);
        }
      }
    }

    buffer += decoder.decode();
    if (buffer.trim()) {
      const parsed = parseSseBlock(buffer);
      if (parsed) {
        onFrame(parsed);
      }
    }
  } finally {
    // 关闭或取消后释放响应阅读器的持有状态。
    reader.releaseLock();
  }
}

// 知识库只消费变更事件名，快照另行请求。
export function getSseStream(
  path: string,
  signal: AbortSignal,
  onEvent: (event: string) => void,
): Promise<void> {
  return readSseStream(path, { method: 'GET', signal }, ({ event }) => onEvent(event));
}

// 对话消费已知事件与 JSON 载荷。协议增加新事件时旧客户端可跳过。
export function postSseStream<TReq>({
  path,
  body,
  signal,
  onEvent,
}: PostSseOptions<TReq>): Promise<void> {
  return readSseStream(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
    signal,
  }, ({ event, data }) => {
    if (!KNOWN_EVENTS.has(event as AgentSseEvent['event'])) return;
    let payload: AgentSseEvent['data'];
    try {
      payload = JSON.parse(data) as AgentSseEvent['data'];
    } catch {
      return;
    }
    onEvent({ event, data: payload } as AgentSseEvent);
  });
}
