// 管理 JSON 与表单请求的认证头、状态、上传进度回调和统一错误处理。

import type { ApiErrorBody } from '@/protocol/api';
import { APP_CONFIG } from '@/shared/config/env';
import { authorizedFetch, authorizedRequest } from './token';

const PUBLIC_AUTH_PATHS = new Set([
  '/auth/login',
  '/auth/register',
  '/auth/send-code',
  '/auth/send-email-code',
  '/auth/registration-status',
  '/auth/check-availability',
]);

export interface UploadProgress {
  loaded: number;
  total: number;
  percent: number;
  phase: 'uploading' | 'processing';
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly detail: ApiErrorBody['detail'];

  constructor(message: string, status: number, code = 'API_ERROR', detail?: ApiErrorBody['detail']) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.detail = detail;
  }
}

async function parseError(response: Response): Promise<ApiError> {
  const body = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;
  const message = body?.message ?? `请求失败 (${response.status})`;
  const code = body?.code ?? 'API_ERROR';
  return new ApiError(message, response.status, code, body?.detail);
}

function tryParseErrorBody(responseText: string): Partial<ApiErrorBody> | null {
  try {
    return JSON.parse(responseText) as Partial<ApiErrorBody>;
  } catch {
    return null;
  }
}

function parseXhrError(status: number, responseText: string): ApiError {
  const body = tryParseErrorBody(responseText);
  if (status === 413 && !body?.message) {
    return new ApiError('上传文件超过网关体积限制 (413)', status, 'PAYLOAD_TOO_LARGE');
  }
  const message = body?.message ?? `请求失败 (${status})`;
  const code = body?.code ?? 'API_ERROR';
  return new ApiError(message, status, code, body?.detail);
}

export async function httpGet<T>(
  path: string,
  params?: Record<string, string | number | undefined>,
  signal?: AbortSignal,
  extraHeaders?: Record<string, string>,
): Promise<T> {
  const search = new URLSearchParams();
  if (params) {
    Object.entries(params).forEach(([key, value]) => {
      if (value !== undefined) {
        search.set(key, String(value));
      }
    });
  }
  const query = search.toString();
  const url = `${APP_CONFIG.apiBase}${path}${query ? `?${query}` : ''}`;

  const response = await authorizedFetch(
    url,
    {
      method: 'GET',
      headers: { 'Content-Type': 'application/json', ...extraHeaders },
      signal,
    },
    !PUBLIC_AUTH_PATHS.has(path.split('?')[0]),
  );

  if (!response.ok) {
    throw await parseError(response);
  }
  return (await response.json()) as T;
}

export async function httpGetBlob(
  path: string,
  signal?: AbortSignal,
  extraHeaders?: Record<string, string>,
): Promise<Blob> {
  const response = await authorizedFetch(
    `${APP_CONFIG.apiBase}${path}`,
    {
      method: 'GET',
      headers: extraHeaders,
      signal,
    },
    !PUBLIC_AUTH_PATHS.has(path.split('?')[0]),
  );

  if (!response.ok) {
    throw await parseError(response);
  }
  return response.blob();
}

export async function httpPost<TReq, TRes>(
  path: string,
  body: TReq,
  signal?: AbortSignal,
  extraHeaders?: Record<string, string>,
): Promise<TRes> {
  const response = await httpPostResponse(path, body, signal, extraHeaders);
  return (await response.json()) as TRes;
}

export async function httpPatch<TReq, TRes>(
  path: string,
  body: TReq,
  signal?: AbortSignal,
  extraHeaders?: Record<string, string>,
): Promise<TRes> {
  const response = await authorizedFetch(
    `${APP_CONFIG.apiBase}${path}`,
    {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json', ...extraHeaders },
      body: JSON.stringify(body),
      signal,
    },
    !PUBLIC_AUTH_PATHS.has(path.split('?')[0]),
  );

  if (!response.ok) {
    throw await parseError(response);
  }
  return (await response.json()) as TRes;
}

export async function httpPostResponse<TReq>(
  path: string,
  body: TReq,
  signal?: AbortSignal,
  extraHeaders?: Record<string, string>,
): Promise<Response> {
  const response = await authorizedFetch(
    `${APP_CONFIG.apiBase}${path}`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', ...extraHeaders },
      body: JSON.stringify(body),
      signal,
    },
    !PUBLIC_AUTH_PATHS.has(path.split('?')[0]),
  );

  if (!response.ok) {
    throw await parseError(response);
  }
  return response;
}

export async function httpPostForm<TRes>(
  path: string,
  formData: FormData,
  signal?: AbortSignal,
): Promise<TRes> {
  const response = await authorizedFetch(`${APP_CONFIG.apiBase}${path}`, {
    method: 'POST',
    body: formData,
    signal,
  });

  if (!response.ok) {
    throw await parseError(response);
  }
  return (await response.json()) as TRes;
}

function sendFormXhr(
  url: string,
  formData: FormData,
  token: string | null,
  onProgress?: (progress: UploadProgress) => void,
  signal?: AbortSignal,
): Promise<{ status: number; text: string }> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST', url, true);
    xhr.withCredentials = true;
    if (token) {
      xhr.setRequestHeader('Authorization', `Bearer ${token}`);
    }

    const onAbort = () => xhr.abort();
    if (signal) {
      if (signal.aborted) {
        reject(new DOMException('上传已取消', 'AbortError'));
        return;
      }
      signal.addEventListener('abort', onAbort, { once: true });
    }
    const cleanup = () => signal?.removeEventListener('abort', onAbort);

    let lastTotal = 0;
    xhr.upload.onprogress = (event) => {
      if (!event.lengthComputable || event.total <= 0) return;
      lastTotal = event.total;
      const percent = Math.min(99, Math.round((event.loaded / event.total) * 100));
      onProgress?.({ loaded: event.loaded, total: event.total, percent, phase: 'uploading' });
    };
    xhr.upload.onload = () => {
      onProgress?.({ loaded: lastTotal, total: lastTotal, percent: 100, phase: 'processing' });
    };

    xhr.onload = () => {
      cleanup();
      resolve({ status: xhr.status, text: xhr.responseText });
    };
    xhr.onerror = () => {
      cleanup();
      reject(new ApiError('网络中断或网关拒绝了本次上传，请检查网络或文件体积后重试', 0, 'NETWORK_ERROR'));
    };
    xhr.onabort = () => {
      cleanup();
      reject(new DOMException('上传已取消', 'AbortError'));
    };
    xhr.send(formData);
  });
}

/** 带实时上传进度（上传百分比 → 服务端处理阶段）的表单上传，复用统一 401 刷新与跨标签页身份保护。 */
export async function httpPostFormWithProgress<TRes>(
  path: string,
  formData: FormData,
  options?: {
    onProgress?: (progress: UploadProgress) => void;
    signal?: AbortSignal;
  },
): Promise<TRes> {
  const url = `${APP_CONFIG.apiBase}${path}`;
  const result = await authorizedRequest({
    signal: options?.signal,
    send: (token) => sendFormXhr(url, formData, token, options?.onProgress, options?.signal),
    getStatus: (res) => res.status,
  });

  if (result.status < 200 || result.status >= 300) {
    throw parseXhrError(result.status, result.text);
  }
  try {
    return JSON.parse(result.text) as TRes;
  } catch {
    throw new ApiError('服务端返回了无效响应格式', result.status || 502, 'INVALID_RESPONSE');
  }
}
