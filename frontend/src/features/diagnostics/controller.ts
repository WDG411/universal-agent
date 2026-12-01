// 对工作区公开调试观察接口，诊断仓库继续维护自己的内部结构。

import { useInspectorStore } from './store';

export function useDiagnostics() {
  const isInspectorOpen = useInspectorStore((state) => state.isOpen);
  const toggleInspector = useInspectorStore((state) => state.toggleOpen);
  const appendInspectorEvent = useInspectorStore((state) => state.appendEvent);
  return { isInspectorOpen, toggleInspector, appendInspectorEvent };
}

export function finishDiagnosticRun(threadId: string, runId: string) {
  useInspectorStore.getState().finishStream(threadId, runId);
}

export function resetDiagnostics() {
  useInspectorStore.getState().resetAll();
}
