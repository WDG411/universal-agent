// 封装浏览器令牌读写和全局 401 回调。兼容原有持久化键。

const TOKEN_KEY = 'learn_agent_access_token';  // 计算或保存 TOKEN_KEY。

type UnauthorizedHandler = () => void;  // 声明 UnauthorizedHandler 的调用入口及其输入约定。

let unauthorizedHandler: UnauthorizedHandler | null = null;  // 计算或保存 unauthorizedHandler。

export function getAccessToken(): string | null {  // 声明 getAccessToken 的调用入口及其输入约定。
  return localStorage.getItem(TOKEN_KEY);  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function setAccessToken(token: string): void {  // 声明 setAccessToken 的调用入口及其输入约定。
  localStorage.setItem(TOKEN_KEY, token);  // 执行 localStorage.setItem，更新或消费当前数据。
}  // 结束或衔接当前声明、表达式或组件参数。

export function clearAccessToken(): void {  // 声明 clearAccessToken 的调用入口及其输入约定。
  localStorage.removeItem(TOKEN_KEY);  // 执行 localStorage.removeItem，更新或消费当前数据。
}  // 结束或衔接当前声明、表达式或组件参数。

export function setUnauthorizedHandler(handler: UnauthorizedHandler | null): void {  // 声明 setUnauthorizedHandler 的调用入口及其输入约定。
  unauthorizedHandler = handler;  // 提供 unauthorizedHandler 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export function notifyUnauthorized(): void {  // 声明 notifyUnauthorized 的调用入口及其输入约定。
  clearAccessToken();  // 执行 clearAccessToken，更新或消费当前数据。
  unauthorizedHandler?.();  // 补全当前数据结构或表达式的这一项。
}  // 结束或衔接当前声明、表达式或组件参数。
