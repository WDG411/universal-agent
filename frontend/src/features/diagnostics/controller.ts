// 对工作区公开调试观察接口，诊断仓库继续维护自己的内部结构。

import { useInspectorStore } from './store';  // 引入 ./store 提供的能力。

export function useDiagnostics() {  // 声明 useDiagnostics 的调用入口及其输入约定。
  const isInspectorOpen = useInspectorStore((state) => state.isOpen);  // 从 Hook 取得并跟踪 isInspectorOpen。
  const toggleInspector = useInspectorStore((state) => state.toggleOpen);  // 从 Hook 取得并跟踪 toggleInspector。
  const appendInspectorEvent = useInspectorStore((state) => state.appendEvent);  // 从 Hook 取得并跟踪 appendInspectorEvent。
  return { isInspectorOpen, toggleInspector, appendInspectorEvent };  // 返回这一分支计算出的对象。
}  // 结束或衔接当前声明、表达式或组件参数。

export function finishDiagnosticRun(threadId: string, runId: string) {  // 声明 finishDiagnosticRun 的调用入口及其输入约定。
  useInspectorStore.getState().finishStream(threadId, runId);  // 执行 useInspectorStore.getState，更新或消费当前数据。
}  // 结束或衔接当前声明、表达式或组件参数。

export function resetDiagnostics() {  // 声明 resetDiagnostics 的调用入口及其输入约定。
  useInspectorStore.getState().resetAll();  // 执行 useInspectorStore.getState，更新或消费当前数据。
}  // 结束或衔接当前声明、表达式或组件参数。
