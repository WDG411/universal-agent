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

export function getSessionKey(token: string | null): string | null {
  try {
    const body = token?.split('.')[1]?.replace(/-/g, '+').replace(/_/g, '/');
    if (!body) return null;
    const payload = JSON.parse(atob(body)) as { sub?: unknown; sid?: unknown };
    const sub = typeof payload.sub === 'string' || typeof payload.sub === 'number' ? String(payload.sub) : '';
    const sid = typeof payload.sid === 'string' ? payload.sid : '';
    if (!sub && !sid) return null;
    return `${sub}:${sid}`;
  } catch {
    return null;
  }
}

function sessionId(token: string | null): string | null {
  try {
    const body = token?.split('.')[1]?.replace(/-/g, '+').replace(/_/g, '/');
    const payload = body ? JSON.parse(atob(body)) as { sid?: unknown } : null;
    return typeof payload?.sid === 'string' ? payload.sid : null;
  } catch {
    return null;
  }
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
    if (result.status === 401) return null;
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
    const result = await fetch(`${APP_CONFIG.apiBase}/auth/logout`, { method: 'POST', credentials: 'same-origin' });
    if (!result.ok) throw new Error('退出失败，请稍后重试');
    clearAccessToken();
  });
}

export async function authorizedFetch(url: string, init: RequestInit, auth = true): Promise<Response> {
  const send = (token: string | null) => {
    const headers = new Headers(init.headers);
    if (token) headers.set('Authorization', `Bearer ${token}`);
    return fetch(url, { ...init, headers, credentials: 'same-origin' });
  };

  const sent = auth ? getAccessToken() : null;
  const startedSessionKey = boundSessionKey;

  // 若共享存储中的令牌已切换为其他账号，禁止旧页面直接携带新令牌发出请求，先触发标签页身份切换。
  if (auth && startedSessionKey !== null && getSessionKey(sent) !== startedSessionKey) {
    sessionChangedHandler?.(sent);
    throw new SessionChangedError();
  }

  const response = await send(sent);

  // 请求在途期间若本页已切换身份，丢弃迟到响应，防止旧账号数据污染新账号缓存。
  if (auth && startedSessionKey !== null && boundSessionKey !== startedSessionKey) {
    await response.body?.cancel();
    throw new SessionChangedError();
  }

  if (!auth || response.status !== 401) return response;

  const replacement = await refreshAccessToken(sent);
  init.signal?.throwIfAborted();

  if (startedSessionKey !== null && boundSessionKey !== startedSessionKey) {
    await response.body?.cancel();
    throw new SessionChangedError();
  }

  if (!replacement) {
    const latest = getAccessToken();
    if (latest === sent) {
      notifyUnauthorized();
    } else if (getSessionKey(latest) !== startedSessionKey) {
      sessionChangedHandler?.(latest);
      await response.body?.cancel();
      throw new SessionChangedError();
    }
    return response;
  }

  await response.body?.cancel();
  const retried = await send(replacement);

  if (startedSessionKey !== null && boundSessionKey !== startedSessionKey) {
    await retried.body?.cancel();
    throw new SessionChangedError();
  }

  if (retried.status === 401 && getAccessToken() === replacement) notifyUnauthorized();
  return retried;
}
