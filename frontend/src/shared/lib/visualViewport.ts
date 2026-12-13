// 统一适配三大移动端浏览器（Chrome / Safari / Firefox）的可视视口与软键盘同步：
// - Chrome 等支持 VirtualKeyboard API 的浏览器：保持原生零延迟实时对齐；
// - Firefox / iOS Safari 等延迟触发 resize 的触屏浏览器：focus 瞬间结合缓存的真实键盘高度平滑预判上移，
//   待真实 resize 抵达后静默校准并更新缓存；同时在 iOS Safari 发生 visualViewport 偏移时锁定可见视口顶部。

const KB_HEIGHT_STORAGE_PREFIX = 'agent_kb_height_v1_';
const MIN_PLAUSIBLE_KB_HEIGHT = 150;
const MAX_KB_HEIGHT_RATIO = 0.65;
const FALLBACK_KB_HEIGHT_RATIO = 0.36;
const PREDICT_SAFETY_REVERT_MS = 650;
const BLUR_RESTORE_DELAY_MS = 80;

const NON_TEXT_INPUT_TYPES = new Set([
  'button',
  'checkbox',
  'color',
  'file',
  'hidden',
  'image',
  'radio',
  'range',
  'reset',
  'submit',
]);

function getOrientationKey(): 'portrait' | 'landscape' {
  return window.innerWidth > window.innerHeight ? 'landscape' : 'portrait';
}

function readCachedKeyboardHeight(fullHeight: number): number {
  const fallback = Math.round(
    Math.min(Math.max(fullHeight * FALLBACK_KB_HEIGHT_RATIO, 260), 380),
  );
  try {
    const raw = window.localStorage.getItem(`${KB_HEIGHT_STORAGE_PREFIX}${getOrientationKey()}`);
    const parsed = raw ? Number.parseInt(raw, 10) : Number.NaN;
    if (
      Number.isFinite(parsed)
      && parsed >= MIN_PLAUSIBLE_KB_HEIGHT
      && parsed <= fullHeight * MAX_KB_HEIGHT_RATIO
    ) {
      return parsed;
    }
  } catch {
    // 隐私模式或禁用存储时回退默认估算高度。
  }
  return fallback;
}

function writeCachedKeyboardHeight(height: number): void {
  try {
    window.localStorage.setItem(
      `${KB_HEIGHT_STORAGE_PREFIX}${getOrientationKey()}`,
      String(Math.round(height)),
    );
  } catch {
    // 忽略存储配额或隐私模式异常。
  }
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement) {
    return !target.disabled && !target.readOnly;
  }
  if (target instanceof HTMLInputElement) {
    if (target.disabled || target.readOnly) return false;
    return !NON_TEXT_INPUT_TYPES.has((target.type || 'text').toLowerCase());
  }
  return false;
}

export function initVisualViewportSync(): () => void {
  if (typeof window === 'undefined') return () => {};

  const root = document.documentElement;
  const vv = window.visualViewport;
  const isTouchMobile = window.matchMedia?.('(pointer: coarse)').matches ?? false;
  // Chrome Android 等已支持原生快速视口收缩与 VirtualKeyboard API，无需预测抢跑；
  // Firefox Android 与 iOS Safari 会在键盘动画结束后才抛出 resize，通过 focus 预判消除遮挡与卡顿。
  const needsFocusPrediction = isTouchMobile && !('virtualKeyboard' in navigator);

  const getViewportHeight = (): number => (
    vv ? Math.min(window.innerHeight, Math.round(vv.height)) : window.innerHeight
  );

  let fullHeight = getViewportHeight();
  let lastOrientation = getOrientationKey();
  let isPredicting = false;
  let safetyTimer: number | null = null;
  let blurTimer: number | null = null;

  const clearTimers = () => {
    if (safetyTimer !== null) {
      window.clearTimeout(safetyTimer);
      safetyTimer = null;
    }
    if (blurTimer !== null) {
      window.clearTimeout(blurTimer);
      blurTimer = null;
    }
  };

  const stopPrediction = () => {
    isPredicting = false;
    delete root.dataset.kbPredicting;
    if (safetyTimer !== null) {
      window.clearTimeout(safetyTimer);
      safetyTimer = null;
    }
  };

  const applyViewportOffset = () => {
    const offsetTop = vv ? Math.max(0, Math.round(vv.offsetTop)) : 0;
    if (offsetTop > 0) {
      root.dataset.kbOffset = 'true';
      root.style.setProperty('--app-viewport-offset-top', `${offsetTop}px`);
    } else {
      delete root.dataset.kbOffset;
      root.style.removeProperty('--app-viewport-offset-top');
    }
  };

  const syncHeight = () => {
    const orientation = getOrientationKey();
    const height = getViewportHeight();
    if (height <= 0) return;

    if (orientation !== lastOrientation) {
      lastOrientation = orientation;
      fullHeight = height;
      stopPrediction();
    }

    const kbDelta = fullHeight - height;
    const keyboardOpened = kbDelta >= MIN_PLAUSIBLE_KB_HEIGHT && kbDelta <= fullHeight * MAX_KB_HEIGHT_RATIO;

    if (keyboardOpened) {
      stopPrediction();
      if (isEditableTarget(document.activeElement)) {
        writeCachedKeyboardHeight(kbDelta);
      }
    } else if (height > fullHeight || (!isEditableTarget(document.activeElement) && height >= fullHeight - 40)) {
      fullHeight = height;
      if (isPredicting) {
        stopPrediction();
      }
    } else if (isPredicting) {
      // 预测期间若收到与未弹出一致的杂散 resize，保持预判状态等待真实收缩或兜底超时。
      applyViewportOffset();
      return;
    }

    root.style.setProperty('--app-viewport-height', `${height}px`);
    applyViewportOffset();
  };

  const handleFocusIn = (event: FocusEvent) => {
    if (!needsFocusPrediction || !isEditableTarget(event.target)) return;
    if (blurTimer !== null) {
      window.clearTimeout(blurTimer);
      blurTimer = null;
    }

    const currentHeight = getViewportHeight();
    // 键盘已处于展开态时无需重复预判。
    if (fullHeight - currentHeight >= MIN_PLAUSIBLE_KB_HEIGHT) return;

    fullHeight = Math.max(fullHeight, currentHeight);
    const predictedKbHeight = readCachedKeyboardHeight(fullHeight);
    const predictedHeight = Math.max(220, fullHeight - predictedKbHeight);

    isPredicting = true;
    root.dataset.kbPredicting = 'true';
    root.style.setProperty('--app-viewport-height', `${predictedHeight}px`);

    if (safetyTimer !== null) window.clearTimeout(safetyTimer);
    safetyTimer = window.setTimeout(() => {
      // 若超时仍未观测到真实视口收缩（如外接物理键盘），自动平滑还原。
      if (!isPredicting) return;
      stopPrediction();
      const actualHeight = getViewportHeight();
      if (actualHeight > 0) {
        root.style.setProperty('--app-viewport-height', `${actualHeight}px`);
      }
      applyViewportOffset();
    }, PREDICT_SAFETY_REVERT_MS);
  };

  const handleFocusOut = () => {
    if (!needsFocusPrediction) return;
    if (blurTimer !== null) window.clearTimeout(blurTimer);
    blurTimer = window.setTimeout(() => {
      blurTimer = null;
      if (isEditableTarget(document.activeElement)) return;
      if (isPredicting) {
        stopPrediction();
        const actualHeight = getViewportHeight();
        if (actualHeight > 0) {
          root.style.setProperty('--app-viewport-height', `${actualHeight}px`);
        }
      }
      applyViewportOffset();
    }, BLUR_RESTORE_DELAY_MS);
  };

  const handleOrientationChange = () => {
    clearTimers();
    stopPrediction();
    lastOrientation = getOrientationKey();
    fullHeight = getViewportHeight();
    syncHeight();
  };

  syncHeight();
  window.addEventListener('resize', syncHeight);
  window.addEventListener('orientationchange', handleOrientationChange);
  vv?.addEventListener('resize', syncHeight);
  vv?.addEventListener('scroll', applyViewportOffset);
  document.addEventListener('focusin', handleFocusIn);
  document.addEventListener('focusout', handleFocusOut);

  return () => {
    clearTimers();
    stopPrediction();
    delete root.dataset.kbOffset;
    root.style.removeProperty('--app-viewport-offset-top');
    window.removeEventListener('resize', syncHeight);
    window.removeEventListener('orientationchange', handleOrientationChange);
    vv?.removeEventListener('resize', syncHeight);
    vv?.removeEventListener('scroll', applyViewportOffset);
    document.removeEventListener('focusin', handleFocusIn);
    document.removeEventListener('focusout', handleFocusOut);
  };
}
