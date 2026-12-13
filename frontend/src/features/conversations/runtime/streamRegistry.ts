// 模块级在途流请求 AbortController 注册表：
// 将不可序列化的 AbortController 实例移出 Zustand store，保持 store 状态纯可序列化，
// 同时提供线程级注册、归属校验与中止原语。

const activeControllers = new Map<string, AbortController>();

export function registerStreamController(threadId: string, controller: AbortController): void {
  activeControllers.set(threadId, controller);
}

export function clearStreamController(threadId: string, expected?: AbortController): void {
  if (expected && activeControllers.get(threadId) !== expected) {
    return;
  }
  activeControllers.delete(threadId);
}

export function isCurrentStreamController(threadId: string, controller: AbortController): boolean {
  return activeControllers.get(threadId) === controller;
}

export function hasActiveStreamController(threadId: string): boolean {
  return activeControllers.has(threadId);
}

export function abortStreamController(threadId: string): void {
  activeControllers.get(threadId)?.abort();
}

export function abortAllStreamControllers(): void {
  activeControllers.forEach((ctrl) => ctrl.abort());
  activeControllers.clear();
}
