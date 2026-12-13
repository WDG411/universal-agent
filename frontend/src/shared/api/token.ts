// 同源标签页共享访问令牌与刷新锁，并维护当前标签页绑定的会话身份，防止跨标签页切换账号时混用身份与缓存。

import { APP_CONFIG } from '@/shared/config/env';

const TOKEN_KEY = 'learn_agent_access_token';
const LOCK_NAME = 'learn-agent-auth-session';

let unauthorizedHandler: (() => void) | null = null;
let sessionChangedHandler: ((nextToken: string | null) => void) | null = null;
let refreshInFlight: Promise<string | null> | null = null;
let localRevision = 0;
let boundSessionKey: string | null = null;

export class SessionChangedError extends Error {
  constructor(message = '登录身份已在其他标签页切换，正在同步新会话') {
    super(message);
    this.name = 'SessionChangedError';
  }
}

export function getAccessToken(): string | null {
  return localStorage.getItem(TOKEN_KEY);
}

function decodeJwtPayload(token: string | null): Record<string, unknown> | null {
  try {
    const raw = token?.split('.')[1];
    if (!raw) return null;
    const normalized = raw.replace(/-/g, '+').replace(/_/g, '/');
    const padded = normalized.padEnd(normalized.length + ((4 - (normalized.length % 4)) % 4), '=');
    const parsed: unknown = JSON.parse(atob(padded));
    return parsed && typeof parsed === 'object' ? (parsed as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

export function getSessionKey(token: string | null): string | null {
  const payload = decodeJwtPayload(token);
  if (!payload) return null;
  const sub = typeof payload.sub === 'string' || typeof payload.sub === 'number' ? String(payload.sub) : '';
  const sid = typeof payload.sid === 'string' ? payload.sid : '';
  if (!sub && !sid) return null;
  return `${sub}:${sid}`;
}

function sessionId(token: string | null): string | null {
  const payload = decodeJwtPayload(token);
  return typeof payload?.sid === 'string' ? payload.sid : null;
}

/** 绑定当前标签页 UI 与查询缓存所属的会话身份。 */
export function bindPageSession(token: string | null): void {
  const nextKey = getSessionKey(token);
  if (nextKey !== boundSessionKey) {
    localRevision += 1;
    boundSessionKey = nextKey;
  }
}

export function setAccessToken(token: string): void {
  if (sessionId(getAccessToken()) !== sessionId(token)) localRevision += 1;
  localStorage.setItem(TOKEN_KEY, token);
}

export function clearAccessToken(): void {
  localRevision += 1;
  boundSessionKey = null;
  localStorage.removeItem(TOKEN_KEY);
}

export function setUnauthorizedHandler(handler: (() => void) | null): void {
  unauthorizedHandler = handler;
}

export function setSessionChangedHandler(handler: ((nextToken: string | null) => void) | null): void {
  sessionChangedHandler = handler;
}

/** 监听其他标签页的登录/登出/切换账号事件，第一时间通知当前标签页清理缓存并切换身份。 */
export function subscribeCrossTabSession(): () => void {
  if (typeof window === 'undefined') return () => {};
  const onStorage = (event: StorageEvent) => {
    if (event.key !== TOKEN_KEY && event.key !== null) return;
    const nextToken = getAccessToken();
    const nextKey = getSessionKey(nextToken);
    if (nextKey !== boundSessionKey) {
      localRevision += 1;
      sessionChangedHandler?.(nextToken);
    }
  };
  window.addEventListener('storage', onStorage);
  return () => window.removeEventListener('storage', onStorage);
}

export function notifyUnauthorized(): void {
  clearAccessToken();
  unauthorizedHandler?.();
}

function serializedAuth<T>(work: () => Promise<T>): Promise<T> {
  return navigator.locks ? navigator.locks.request(LOCK_NAME, work) : work();
}

function revisionMatches(revision: number): boolean {
  return revision === localRevision;
}

export function refreshAccessToken(observed: string | null = getAccessToken()): Promise<string | null> {
  const current = getAccessToken();
  const expected = sessionId(observed);
  const accept = (token: string | null) => (!observed || (expected && sessionId(token) === expected)) ? token : null;
  if (current && current !== observed) return Promise.resolve(accept(current));
  if (refreshInFlight) return refreshInFlight.then(accept);
  const revision = localRevision;
  const request = serializedAuth(async () => {
    const latest = getAccessToken();
    if (latest !== observed || !revisionMatches(revision)) return accept(latest);
    const result = await fetch(`${APP_CONFIG.apiBase}/auth/refresh`, { method: 'POST', credentials: 'same-origin' });
    if (result.status === 401 || result.status === 404) return null;
    if (!result.ok) throw new Error('会话刷新暂不可用');
    const body = await result.json() as { access_token?: unknown };
    if (typeof body.access_token !== 'string' || !revisionMatches(revision)) return null;
    if (accept(body.access_token) === null) return null;
    setAccessToken(body.access_token);
    return body.access_token;
  });
  refreshInFlight = request.finally(() => { refreshInFlight = null; });
  return refreshInFlight.then(accept);
}

export async function logoutAuthSession(): Promise<void> {
  await serializedAuth(async () => {
    const token = getAccessToken();
    const headers: Record<string, string> = {};
    if (token) headers.Authorization = `Bearer ${token}`;
    try {
      await fetch(`${APP_CONFIG.apiBase}/auth/logout`, {
        method: 'POST',
        headers,
        credentials: 'same-origin',
      });
    } finally {
      clearAccessToken();
    }
  });
}

export interface AuthorizedRequestOptions<T> {
  send: (token: string | null) => Promise<T>;
  getStatus: (result: T) => number;
  discard?: (result: T) => Promise<void> | void;
  auth?: boolean;
  signal?: AbortSignal | null;
}

/** 统一鉴权与 401 刷新重试状态机（fetch 与 XHR 上传共用），同时守护跨标签页身份切换。 */
export async function authorizedRequest<T>({
  send,
  getStatus,
  discard,
  auth = true,
  signal,
}: AuthorizedRequestOptions<T>): Promise<T> {
  const sent = auth ? getAccessToken() : null;
  const startedSessionKey = boundSessionKey;

  if (auth && startedSessionKey !== null && getSessionKey(sent) !== startedSessionKey) {
    sessionChangedHandler?.(sent);
    throw new SessionChangedError();
  }

  const response = await send(sent);

  if (auth && startedSessionKey !== null && boundSessionKey !== startedSessionKey) {
    await discard?.(response);
    throw new SessionChangedError();
  }

  if (!auth || getStatus(response) !== 401) return response;

  let replacement: string | null;
  try {
    replacement = await refreshAccessToken(sent);
  } catch (error) {
    await discard?.(response);
    throw error;
  }
  if (signal?.aborted) {
    await discard?.(response);
    signal.throwIfAborted();
  }

  if (startedSessionKey !== null && boundSessionKey !== startedSessionKey) {
    await discard?.(response);
    throw new SessionChangedError();
  }

  if (!replacement) {
    const latest = getAccessToken();
    if (latest === sent) {
      notifyUnauthorized();
    } else if (getSessionKey(latest) !== startedSessionKey) {
      sessionChangedHandler?.(latest);
      await discard?.(response);
      throw new SessionChangedError();
    }
    return response;
  }

  await discard?.(response);
  const retried = await send(replacement);

  if (startedSessionKey !== null && boundSessionKey !== startedSessionKey) {
    await discard?.(retried);
    throw new SessionChangedError();
  }

  if (getStatus(retried) === 401 && getAccessToken() === replacement) {
    notifyUnauthorized();
  }
  return retried;
}

export function authorizedFetch(url: string, init: RequestInit, auth = true): Promise<Response> {
  return authorizedRequest({
    auth,
    signal: init.signal,
    send: (token) => {
      const headers = new Headers(init.headers);
      if (token) headers.set('Authorization', `Bearer ${token}`);
      return fetch(url, { ...init, headers, credentials: 'same-origin' });
    },
    getStatus: (response) => response.status,
    discard: (response) => response.body?.cancel(),
  });
}
