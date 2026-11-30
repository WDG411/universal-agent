import type { ApiErrorBody } from '@/protocol/api';
import { APP_CONFIG } from '@/shared/config/env';
import { getAccessToken, notifyUnauthorized } from './token';

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(message: string, status: number, code = 'API_ERROR') {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
  }
}

function buildHeaders(extra?: HeadersInit): HeadersInit {
  const token = getAccessToken();
  return {
    'Content-Type': 'application/json',
    ...(token ? { Authorization: `Bearer ${token}` } : {}),
    ...extra,
  };
}

async function parseError(response: Response): Promise<ApiError> {
  const body = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;
  const message = body?.message ?? `请求失败 (${response.status})`;
  const code = body?.code ?? 'API_ERROR';
  if (response.status === 401) {
    notifyUnauthorized();
  }
  return new ApiError(message, response.status, code);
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

  const response = await fetch(url, {
    method: 'GET',
    headers: buildHeaders(),
    signal,
  });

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
  const response = await fetch(`${APP_CONFIG.apiBase}${path}`, {
    method: 'POST',
    headers: buildHeaders(),
    body: JSON.stringify(body),
    signal,
  });

  if (!response.ok) {
    throw await parseError(response);
  }
  return (await response.json()) as TRes;
}

export async function httpPostForm<TRes>(
  path: string,
  formData: FormData,
  signal?: AbortSignal,
): Promise<TRes> {
  const token = getAccessToken();
  const response = await fetch(`${APP_CONFIG.apiBase}${path}`, {
    method: 'POST',
    headers: {
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: formData,
    signal,
  });

  if (!response.ok) {
    throw await parseError(response);
  }
  return (await response.json()) as TRes;
}
