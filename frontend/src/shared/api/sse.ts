// 用 fetch 解析 SSE 文本帧，支持 Bearer、GET/POST 和 AbortSignal。

import type { ApiErrorBody } from '@/protocol/api';  // 复用前后端互通的数据契约。
import type { AgentSseEvent } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { APP_CONFIG } from '@/shared/config/env';  // 引入 @/shared/config/env 提供的能力。
import { ApiError } from './http';  // 引入 ./http 提供的能力。
import { getAccessToken, notifyUnauthorized } from './token';  // 引入 ./token 提供的能力。

export interface PostSseOptions<TReq> {  // 定义 PostSseOptions 所使用的字段或可选类型。
  path: string;  // 提供 path 的值或类型约束。
  body: TReq;  // 记录HTTP 请求正文。
  signal?: AbortSignal;  // 记录取消请求和停止读流的信号。
  onEvent: (event: AgentSseEvent) => void;  // 将 onEvent 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

const KNOWN_EVENTS = new Set<AgentSseEvent['event']>([  // 计算或保存 KNOWN_EVENTS。
  'run_start',  // 使用这段固定文本、标签或类名。
  'thread_title',  // 使用这段固定文本、标签或类名。
  'node_start',  // 使用这段固定文本、标签或类名。
  'node_end',  // 使用这段固定文本、标签或类名。
  'token',  // 使用这段固定文本、标签或类名。
  'answer',  // 使用这段固定文本、标签或类名。
  'progress',  // 使用这段固定文本、标签或类名。
  'message_remove',  // 使用这段固定文本、标签或类名。
  'tool_call',  // 使用这段固定文本、标签或类名。
  'tool_result',  // 使用这段固定文本、标签或类名。
  'interrupt',  // 使用这段固定文本、标签或类名。
  'state_update',  // 使用这段固定文本、标签或类名。
  'error',  // 使用这段固定文本、标签或类名。
  'done',  // 使用这段固定文本、标签或类名。
]);  // 结束或衔接当前声明、表达式或组件参数。

// 跳过心跳，拼接多行 data 字段，完整事件以空行分隔。
function parseSseBlock(block: string): { event: string; data: string } | null {  // 声明 parseSseBlock 的调用入口及其输入约定。
  const lines = block.split(/\r?\n/);  // 计算或保存 lines。
  let eventName = '';  // 计算或保存 eventName。
  const dataLines: string[] = [];  // 计算或保存 dataLines。

  for (const line of lines) {  // 补全当前数据结构或表达式的这一项。
    if (!line || line.startsWith(':')) {  // 仅在当前条件满足时执行后续逻辑。
      continue;  // 补全当前数据结构或表达式的这一项。
    }  // 结束或衔接当前声明、表达式或组件参数。
    if (line.startsWith('event:')) {  // 仅在当前条件满足时执行后续逻辑。
      eventName = line.slice(6).trim();  // 提供 eventName 的值或类型约束。
    } else if (line.startsWith('data:')) {  // 前面的条件未满足时处理替代路径。
      dataLines.push(line.slice(5).trimStart());  // 执行 dataLines.push，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  if (!eventName || dataLines.length === 0) {  // 仅在当前条件满足时执行后续逻辑。
    return null;  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return { event: eventName, data: dataLines.join('\n') };  // 返回这一分支计算出的对象。
}  // 结束或衔接当前声明、表达式或组件参数。

// 先核验 HTTP 状态和内容类型，再从响应体读取连续字节。
async function readSseStream(  // 声明 readSseStream 的调用入口及其输入约定。
  path: string,  // 提供 path 的值或类型约束。
  request: RequestInit,  // 提供 request 的值或类型约束。
  onFrame: (frame: { event: string; data: string }) => void,  // 将 onFrame 交给此控件处理交互。
): Promise<void> {  // 补全当前数据结构或表达式的这一项。
  const token = getAccessToken();  // 计算或保存登录后的访问令牌。
  const response = await fetch(`${APP_CONFIG.apiBase}${path}`, {  // 计算或保存 response。
    ...request,  // 展开已有属性，供当前对象或组件复用。
    headers: {  // 记录需发送的请求头。
      Accept: 'text/event-stream',  // 提供 Accept 的值或类型约束。
      ...(token ? { Authorization: `Bearer ${token}` } : {}),  // 展开已有属性，供当前对象或组件复用。
      ...request.headers,  // 展开已有属性，供当前对象或组件复用。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。

  if (!response.ok || !response.body) {  // 仅在当前条件满足时执行后续逻辑。
    const errBody = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;  // 计算或保存 errBody。
    if (response.status === 401) {  // 仅在当前条件满足时执行后续逻辑。
      notifyUnauthorized();  // 执行 notifyUnauthorized，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
    throw new ApiError(  // 将当前失败向请求或组件的错误边界传递。
      errBody?.message ?? `流式请求失败 (${response.status})`,  // 补全当前数据结构或表达式的这一项。
      response.status,  // 补全当前数据结构或表达式的这一项。
      errBody?.code ?? 'SSE_HTTP_ERROR',  // 补全当前数据结构或表达式的这一项。
    );  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  if (!response.headers.get('Content-Type')?.includes('text/event-stream')) {  // 仅在当前条件满足时执行后续逻辑。
    await response.body.cancel();  // 等待此异步操作完成再继续。
    throw new ApiError('接口未返回 SSE 事件流', response.status, 'SSE_INVALID_RESPONSE');  // 将当前失败向请求或组件的错误边界传递。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const reader = response.body.getReader();  // 计算或保存 reader。
  const decoder = new TextDecoder('utf-8');  // 计算或保存 decoder。
  let buffer = '';  // 计算或保存 buffer。

  try {  // 执行可能失败的操作并进入相应清理或恢复分支。
    while (true) {  // 补全当前数据结构或表达式的这一项。
      const { value, done } = await reader.read();  // 补全当前数据结构或表达式的这一项。
      if (done) {  // 仅在当前条件满足时执行后续逻辑。
        break;  // 补全当前数据结构或表达式的这一项。
      }  // 结束或衔接当前声明、表达式或组件参数。
      // 保留解码器跨块状态，避免网络边界截断一个 UTF-8 字符。
      buffer += decoder.decode(value, { stream: true });  // 补全当前数据结构或表达式的这一项。
      const blocks = buffer.split(/\r?\n\r?\n/);  // 计算或保存 blocks。
      buffer = blocks.pop() ?? '';  // 提供 buffer 的值或类型约束。

      for (const block of blocks) {  // 补全当前数据结构或表达式的这一项。
        const parsed = parseSseBlock(block);  // 计算或保存 parsed。
        if (parsed) {  // 仅在当前条件满足时执行后续逻辑。
          onFrame(parsed);  // 执行 onFrame，更新或消费当前数据。
        }  // 结束或衔接当前声明、表达式或组件参数。
      }  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    buffer += decoder.decode();  // 补全当前数据结构或表达式的这一项。
    if (buffer.trim()) {  // 仅在当前条件满足时执行后续逻辑。
      const parsed = parseSseBlock(buffer);  // 计算或保存 parsed。
      if (parsed) {  // 仅在当前条件满足时执行后续逻辑。
        onFrame(parsed);  // 执行 onFrame，更新或消费当前数据。
      }  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  } finally {  // 成功和失败时都回收这次操作占用的状态。
    // 关闭或取消后释放响应阅读器的持有状态。
    reader.releaseLock();  // 执行 reader.releaseLock，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 知识库只消费变更事件名，快照另行请求。
export function getSseStream(  // 声明 getSseStream 的调用入口及其输入约定。
  path: string,  // 提供 path 的值或类型约束。
  signal: AbortSignal,  // 记录取消请求和停止读流的信号。
  onEvent: (event: string) => void,  // 将 onEvent 交给此控件处理交互。
): Promise<void> {  // 补全当前数据结构或表达式的这一项。
  return readSseStream(path, { method: 'GET', signal }, ({ event }) => onEvent(event));  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

// 对话消费已知事件与 JSON 载荷。协议增加新事件时旧客户端可跳过。
export function postSseStream<TReq>({  // 声明 postSseStream 的调用入口及其输入约定。
  path,  // 补全当前数据结构或表达式的这一项。
  body,  // 补全当前数据结构或表达式的这一项。
  signal,  // 补全当前数据结构或表达式的这一项。
  onEvent,  // 补全当前数据结构或表达式的这一项。
}: PostSseOptions<TReq>): Promise<void> {  // 补全当前数据结构或表达式的这一项。
  return readSseStream(path, {  // 以当前分支的结果结束本步骤。
    method: 'POST',  // 提供 method 的值或类型约束。
    headers: { 'Content-Type': 'application/json' },  // 记录需发送的请求头。
    body: JSON.stringify(body),  // 记录HTTP 请求正文。
    signal,  // 补全当前数据结构或表达式的这一项。
  }, ({ event, data }) => {  // 补全当前数据结构或表达式的这一项。
    if (!KNOWN_EVENTS.has(event as AgentSseEvent['event'])) return;  // 仅在当前条件满足时执行后续逻辑。
    let payload: AgentSseEvent['data'];  // 补全当前数据结构或表达式的这一项。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      payload = JSON.parse(data) as AgentSseEvent['data'];  // 提供 payload 的值或类型约束。
    } catch {  // 补全当前数据结构或表达式的这一项。
      return;  // 补全当前数据结构或表达式的这一项。
    }  // 结束或衔接当前声明、表达式或组件参数。
    onEvent({ event, data: payload } as AgentSseEvent);  // 执行 onEvent，更新或消费当前数据。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
