// 单页和支持 Web Locks 的同源标签页共享刷新过程，避免轮换令牌被重复消费。

import { APP_CONFIG } from '@/shared/config/env';  // 访问同源认证 API。

const TOKEN_KEY = 'learn_agent_access_token';  // Access Token 跨标签页同步，刷新凭证由 HttpOnly Cookie 管理。
const LOCK_NAME = 'learn-agent-auth-session';  // 登录会话刷新与退出使用同一浏览器互斥锁。
let unauthorizedHandler: (() => void) | null = null;  // 统一通知应用清理旧身份。
let refreshInFlight: Promise<string | null> | null = null;  // 合并本页同时出现的刷新。
let localRevision = 0;  // 拦截退出后才返回的刷新响应。

export function getAccessToken(): string | null {  // 读取当前同源访问令牌。
  return localStorage.getItem(TOKEN_KEY);  // 标签页在取得锁后会读到最新值。
}  // 结束读取。

export function setAccessToken(token: string): void {  // 保存登录或刷新返回的短期令牌。
  if (sessionId(getAccessToken()) !== sessionId(token)) localRevision += 1;  // 其他会话的迟到刷新不能覆盖当前登录。
  localStorage.setItem(TOKEN_KEY, token);  // 新请求即时使用最新访问凭证。
}  // 结束保存。

export function clearAccessToken(): void {  // 撤销当前页面已知的授权。
  localRevision += 1;  // 使仍在运行的旧刷新结果失效。
  localStorage.removeItem(TOKEN_KEY);  // 通知同源其它页面令牌已清除。
}  // 结束令牌清理。

export function setUnauthorizedHandler(handler: (() => void) | null): void {  // 应用壳绑定会话回收动作。
  unauthorizedHandler = handler;  // 只存当前挂载的全局清理钩子。
}  // 结束监听注册。

export function notifyUnauthorized(): void {  // 刷新彻底失败时回收当前会话。
  clearAccessToken();  // 清除短期访问令牌。
  unauthorizedHandler?.();  // 清理用户、查询、诊断和实时执行状态。
}  // 结束失效处理。

function sessionId(token: string | null): string | null {  // 从 JWT 关联本地请求与原登录会话。
  try {  // 这些字段仅用于本地筛选，服务端仍核验签名。
    const body = token?.split('.')[1]?.replace(/-/g, '+').replace(/_/g, '/');  // 还原 Base64URL 编码。
    const payload = body ? JSON.parse(atob(body)) as { sid?: unknown } : null;  // 读取会话标识。
    return typeof payload?.sid === 'string' ? payload.sid : null;  // 仅采用合法类型。
  } catch {  // 畸形旧凭证不参与跨会话比较。
    return null;  // 交由服务端判定令牌有效性。
  }  // 结束解码。
}  // 结束本地身份匹配。

function serializedAuth<T>(work: () => Promise<T>): Promise<T> {  // 在支持 Web Locks 的页面间序列化轮换。
  return navigator.locks ? navigator.locks.request(LOCK_NAME, work) : work();  // 同页 Promise 仍保护并发刷新。
}  // 结束浏览器锁入口。

function refreshAccessToken(observed: string | null = getAccessToken()): Promise<string | null> {  // 按发生 401 时的令牌刷新。
  const current = getAccessToken();  // 可能已有另一个请求完成刷新。
  const expected = sessionId(observed);  // 原请求必须留在同一登录会话。
  const accept = (token: string | null) => (!observed || (expected && sessionId(token) === expected)) ? token : null;  // 防止跨账号重放。
  if (current && current !== observed) return Promise.resolve(accept(current));  // 优先复用已轮换的令牌。
  if (refreshInFlight) return refreshInFlight.then(accept);  // 所有并发调用等待这一轮请求。
  const revision = localRevision;  // 记录开始刷新时的本地状态。
  const request = serializedAuth(async () => {  // 等待另一个标签页释放刷新锁。
    const latest = getAccessToken();  // 取得锁后重新读取当前令牌。
    if (latest !== observed || !revisionMatches(revision)) return accept(latest);  // 已切换或刷新时跳过网络请求。
    const result = await fetch(`${APP_CONFIG.apiBase}/auth/refresh`, { method: 'POST', credentials: 'same-origin' });  // Cookie 随同源请求发送。
    if (result.status === 401) return null;  // 会话确实已失效。
    if (!result.ok) throw new Error('会话刷新暂不可用');  // 暂时故障交给请求错误界面处理。
    const body = await result.json() as { access_token?: unknown };  // 读取新的访问令牌。
    if (typeof body.access_token !== 'string' || !revisionMatches(revision)) return null;  // 拒绝迟到或畸形凭证。
    if (accept(body.access_token) === null) return null;  // 阻止旧请求切换到另一个人的登录会话。
    setAccessToken(body.access_token);  // 更新当前标签页和同源其它标签页。
    return body.access_token;  // 在同一会话内重试原请求。
  });  // 结束共享刷新事务。
  refreshInFlight = request.finally(() => { refreshInFlight = null; });  // 下一次 401 可重新发起刷新。
  return refreshInFlight.then(accept);  // 再按当前请求的原始会话核验。
}  // 结束刷新入口。

function revisionMatches(revision: number): boolean {  // 判定刷新期间本页是否关闭过会话。
  return revision === localRevision;  // 退出后拒绝旧 Promise 恢复登录。
}  // 结束检查。

export async function logoutAuthSession(): Promise<void> {  // 服务器先撤销会话，然后应用回收本地数据。
  await serializedAuth(async () => {  // 和跨标签页刷新保持串行。
    const result = await fetch(`${APP_CONFIG.apiBase}/auth/logout`, { method: 'POST', credentials: 'same-origin' });  // 使用最新 Cookie 撤销会话。
    if (!result.ok) throw new Error('退出失败，请稍后重试');  // 保留当前状态供用户再次提交。
    clearAccessToken();  // 所有同源标签页可感知登出。
  });  // 服务端撤销成功后释放浏览器锁。
}  // 结束主动登出。

export async function authorizedFetch(url: string, init: RequestInit, auth = true): Promise<Response> {  // JSON、表单和 SSE 统一处理鉴权重试。
  const send = (token: string | null) => {  // 根据实际发送的令牌构造请求头。
    const headers = new Headers(init.headers);  // 保留其它调用方声明的 Header。
    if (token) headers.set('Authorization', `Bearer ${token}`);  // 按当前登录状态注入 Bearer。
    return fetch(url, { ...init, headers, credentials: 'same-origin' });  // 透传请求体与取消信号。
  };  // 结束构造请求。
  const sent = auth ? getAccessToken() : null;  // 公开登录和注册不触发自动刷新。
  const response = await send(sent);  // 先正常调用。
  if (!auth || response.status !== 401) return response;  // 只有受保护请求收到 401 才进行轮换。
  const replacement = await refreshAccessToken(sent);  // 并发刷新由同一 Promise 汇合。
  init.signal?.throwIfAborted();  // 已取消的原请求不执行续发。
  if (!replacement) {  // 当前会话无法获得新令牌。
    if (getAccessToken() === sent) notifyUnauthorized();  // 避免旧请求清掉并发登录的新账号。
    return response;  // 保持原始错误详情供页面展示。
  }  // 结束无法刷新的分支。
  await response.body?.cancel();  // 释放首次 401 的响应体。
  const retried = await send(replacement);  // 最多重放一次。
  if (retried.status === 401 && getAccessToken() === replacement) notifyUnauthorized();  // 再次拒绝即丢弃当前会话。
  return retried;  // 沿用原调用的结果类型。
}  // 结束统一认证请求。
