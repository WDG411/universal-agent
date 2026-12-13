import type { ApiErrorPayload } from '@/protocol/auth';
import { secretTransport } from '@/shared/lib/secretTransport';

export class HttpError extends Error {
  readonly status: number;
  readonly code: string;
  readonly requestId?: string;

  constructor(status: number, code: string, message: string, requestId?: string) {
    super(message);
    this.name = 'HttpError';
    this.status = status;
    this.code = code;
    this.requestId = requestId;
  }
}

export interface ApiRequestOptions extends Omit<RequestInit, 'body' | 'headers'> {
  headers?: Record<string, string>;
  body?: unknown;
  withClientPubkey?: boolean;
  skipAuth?: boolean;
  fetchImpl?: typeof fetch;
}

type TokenProvider = () => string | null;
type UnauthorizedHandler = () => void;

let tokenProvider: TokenProvider = () => null;
let unauthorizedHandler: UnauthorizedHandler | null = null;

export function configureAuthTokenProvider(provider: TokenProvider): void {
  tokenProvider = provider;
}

export function configureUnauthorizedHandler(handler: UnauthorizedHandler | null): void {
  unauthorizedHandler = handler;
}

export function getAuthToken(): string | null {
  return tokenProvider();
}

export async function buildRequestHeaders(
  options: Pick<ApiRequestOptions, 'headers' | 'withClientPubkey' | 'skipAuth'> = {},
  hasJsonBody = false,
): Promise<Headers> {
  const headers = new Headers(options.headers);
  if (hasJsonBody && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  if (!options.skipAuth) {
    const token = tokenProvider();
    if (token && !headers.has('Authorization')) {
      headers.set('Authorization', `Bearer ${token}`);
    }
  }
  if (options.withClientPubkey) {
    const pubkey = await secretTransport.getClientPubkeyHeader();
    headers.set('X-Client-Pubkey', pubkey);
  }
  return headers;
}

async function parseErrorResponse(response: Response): Promise<HttpError> {
  let code = `HTTP_${response.status}`;
  let message = response.statusText || '请求失败';
  let requestId: string | undefined;

  try {
    const payload = (await response.json()) as Partial<ApiErrorPayload> & { detail?: string };
    if (typeof payload.code === 'string' && payload.code) {
      code = payload.code;
    }
    if (typeof payload.message === 'string' && payload.message) {
      message = payload.message;
    } else if (typeof payload.detail === 'string' && payload.detail) {
      message = payload.detail;
    }
    if (typeof payload.request_id === 'string') {
      requestId = payload.request_id;
    }
  } catch {
    // 忽略非 JSON 错误体
  }

  return new HttpError(response.status, code, message, requestId);
}

export async function apiFetch<T>(url: string, options: ApiRequestOptions = {}): Promise<T> {
  const { body, withClientPubkey, skipAuth, fetchImpl, headers: customHeaders, ...rest } = options;
  const isFormData = typeof FormData !== 'undefined' && body instanceof FormData;
  const hasJsonBody = body !== undefined && !isFormData && typeof body !== 'string';
  const headers = await buildRequestHeaders(
    { headers: customHeaders, withClientPubkey, skipAuth },
    hasJsonBody,
  );

  const requestBody: BodyInit | undefined =
    body === undefined
      ? undefined
      : isFormData || typeof body === 'string'
        ? body
        : JSON.stringify(body);

  const runner = fetchImpl ?? globalThis.fetch;
  const response = await runner(url, {
    ...rest,
    headers,
    body: requestBody,
  });

  if (!response.ok) {
    if (response.status === 401 && unauthorizedHandler && !skipAuth) {
      unauthorizedHandler();
    }
    throw await parseErrorResponse(response);
  }

  if (response.status === 204) {
    return undefined as T;
  }

  const contentType = response.headers.get('content-type') ?? '';
  if (contentType.includes('application/json')) {
    return (await response.json()) as T;
  }
  return (await response.text()) as T;
}

export function apiGet<T>(url: string, options: Omit<ApiRequestOptions, 'method' | 'body'> = {}) {
  return apiFetch<T>(url, { ...options, method: 'GET' });
}

export function apiPost<T>(
  url: string,
  body?: unknown,
  options: Omit<ApiRequestOptions, 'method' | 'body'> = {},
) {
  return apiFetch<T>(url, { ...options, method: 'POST', body });
}

export function apiPatch<T>(
  url: string,
  body?: unknown,
  options: Omit<ApiRequestOptions, 'method' | 'body'> = {},
) {
  return apiFetch<T>(url, { ...options, method: 'PATCH', body });
}

export function apiPut<T>(
  url: string,
  body?: unknown,
  options: Omit<ApiRequestOptions, 'method' | 'body'> = {},
) {
  return apiFetch<T>(url, { ...options, method: 'PUT', body });
}

export function apiDelete<T>(
  url: string,
  options: Omit<ApiRequestOptions, 'method' | 'body'> = {},
) {
  return apiFetch<T>(url, { ...options, method: 'DELETE' });
}
