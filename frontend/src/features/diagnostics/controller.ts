// 对工作区公开右侧工作面板与调试观察接口，诊断仓库继续维护自己的内部结构。

import { useInspectorStore, type SourceTabPayload } from './store';

export function useDiagnostics() {
  const isInspectorOpen = useInspectorStore((state) => state.isOpen);
  const toggleInspector = useInspectorStore((state) => state.toggleOpen);
  const appendInspectorEvent = useInspectorStore((state) => state.appendEvent);
  const openSourceTab = useInspectorStore((state) => state.openSourceTab);
  return { isInspectorOpen, toggleInspector, appendInspectorEvent, openSourceTab };
}

export function openSidePanelSourceTab(payload: SourceTabPayload) {
  useInspectorStore.getState().openSourceTab(payload);
}

export function finishDiagnosticRun(threadId: string, runId: string) {
  useInspectorStore.getState().finishStream(threadId, runId);
}

export function resetDiagnostics() {
  useInspectorStore.getState().resetAll();
}
