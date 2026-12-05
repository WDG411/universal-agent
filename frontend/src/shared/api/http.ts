// 管理 JSON 与表单请求的认证头、状态和统一错误处理。

import type { ApiErrorBody } from '@/protocol/api';
import { APP_CONFIG } from '@/shared/config/env';
import { authorizedFetch } from './token';

const PUBLIC_AUTH_PATHS = new Set([
  '/auth/login',
  '/auth/register',
  '/auth/send-email-code',
  '/auth/registration-status',
]);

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

export async function httpGet<T>(
  path: string,
  params?: Record<string, string | number | undefined>,
  signal?: AbortSignal,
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
      headers: { 'Content-Type': 'application/json' },
      signal,
    },
    !PUBLIC_AUTH_PATHS.has(path),
  );

  if (!response.ok) {
    throw await parseError(response);
  }
  return (await response.json()) as T;
}

export async function httpPost<TReq, TRes>(
  path: string,
  body: TReq,
  signal?: AbortSignal,
): Promise<TRes> {
  const response = await httpPostResponse(path, body, signal);
  return (await response.json()) as TRes;
}

export async function httpPostResponse<TReq>(path: string, body: TReq, signal?: AbortSignal): Promise<Response> {
  const response = await authorizedFetch(
    `${APP_CONFIG.apiBase}${path}`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal,
    },
    !PUBLIC_AUTH_PATHS.has(path),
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
