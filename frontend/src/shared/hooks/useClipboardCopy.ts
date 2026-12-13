// 统一剪贴板复制 Hook：收敛复制反馈状态并在组件卸载或重复触发时自动清理定时器。

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

export interface ClipboardCopyControllerOptions {
  resetMs?: number;
  writeText?: (text: string) => Promise<void>;
  onCopiedChange: (copied: boolean) => void;
}

export function createClipboardCopyController({
  resetMs = 1600,
  writeText,
  onCopiedChange,
}: ClipboardCopyControllerOptions) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;

  function clearTimer() {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function reset() {
    clearTimer();
    if (!disposed) {
      onCopiedChange(false);
    }
  }

  function dispose() {
    disposed = true;
    clearTimer();
  }

  async function copy(text: string): Promise<boolean> {
    if (!text || disposed) return false;
    const writer = writeText ?? ((value: string) => navigator.clipboard.writeText(value));
    try {
      await writer(text);
      if (disposed) return false;
      clearTimer();
      onCopiedChange(true);
      timer = setTimeout(() => {
        timer = null;
        if (!disposed) {
          onCopiedChange(false);
        }
      }, resetMs);
      return true;
    } catch {
      // 非安全上下文或权限受限时静默降级，避免未捕获 Promise 异常
      return false;
    }
  }

  return { copy, reset, dispose };
}

export function useClipboardCopy(resetMs = 1600) {
  const [copied, setCopied] = useState(false);
  const controllerRef = useRef<ReturnType<typeof createClipboardCopyController> | null>(null);

  useEffect(() => {
    const controller = createClipboardCopyController({
      resetMs,
      onCopiedChange: setCopied,
    });
    controllerRef.current = controller;
    return () => {
      controller.dispose();
      if (controllerRef.current === controller) {
        controllerRef.current = null;
      }
    };
  }, [resetMs]);

  const copy = useCallback(async (text: string): Promise<boolean> => {
    const controller = controllerRef.current;
    if (!controller) return false;
    return controller.copy(text);
  }, []);

  const reset = useCallback(() => {
    controllerRef.current?.reset();
  }, []);

  return useMemo(() => ({ copied, copy, reset }), [copied, copy, reset]);
}
