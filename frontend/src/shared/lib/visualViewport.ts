// 监听移动端 visualViewport 变化，实时同步可见视口高度并仅在软键盘开关时启用平滑过渡动效。

export const KEYBOARD_RESIZE_EVENT = 'app:keyboard-resize';

export interface KeyboardResizeDetail {
  open: boolean;
  height: number;
}

const KEYBOARD_DELTA_THRESHOLD = 80;
const KEYBOARD_TRANSITION_MS = 280;

export function initVisualViewportSync(): () => void {
  if (typeof window === 'undefined') return () => {};

  const root = document.documentElement;
  const vv = window.visualViewport;
  let lastWidth = vv ? Math.round(vv.width) : window.innerWidth;
  let lastHeight = vv ? Math.round(vv.height) : window.innerHeight;
  let maxHeight = lastHeight;
  let transitionTimer: number | undefined;

  const syncHeight = () => {
    const width = vv ? Math.round(vv.width) : window.innerWidth;
    const height = vv ? Math.round(vv.height) : window.innerHeight;
    if (height <= 0) return;

    const sameOrientation = Math.abs(width - lastWidth) < 2;
    if (!sameOrientation) {
      maxHeight = height;
    } else if (height > maxHeight) {
      maxHeight = height;
    }

    const delta = Math.abs(height - lastHeight);
    const isKeyboardTransition = sameOrientation && delta >= KEYBOARD_DELTA_THRESHOLD;

    if (isKeyboardTransition) {
      root.dataset.kbAnimating = 'true';
      window.clearTimeout(transitionTimer);
      transitionTimer = window.setTimeout(() => {
        delete root.dataset.kbAnimating;
      }, KEYBOARD_TRANSITION_MS);
    }

    root.style.setProperty('--app-viewport-height', `${height}px`);
    const keyboardOpen = maxHeight - height >= KEYBOARD_DELTA_THRESHOLD;
    root.dataset.keyboardOpen = keyboardOpen ? 'true' : 'false';

    // 软键盘弹起时部分移动端浏览器会平移可视视口，及时归零避免顶栏被顶出屏幕。
    if (vv && vv.offsetTop > 0) {
      window.scrollTo(0, 0);
    }

    if (isKeyboardTransition) {
      window.dispatchEvent(
        new CustomEvent<KeyboardResizeDetail>(KEYBOARD_RESIZE_EVENT, {
          detail: { open: keyboardOpen, height },
        }),
      );
    }

    lastWidth = width;
    lastHeight = height;
  };

  syncHeight();
  window.addEventListener('resize', syncHeight);
  window.addEventListener('orientationchange', syncHeight);
  vv?.addEventListener('resize', syncHeight);
  vv?.addEventListener('scroll', syncHeight);

  return () => {
    window.clearTimeout(transitionTimer);
    delete root.dataset.kbAnimating;
    window.removeEventListener('resize', syncHeight);
    window.removeEventListener('orientationchange', syncHeight);
    vv?.removeEventListener('resize', syncHeight);
    vv?.removeEventListener('scroll', syncHeight);
  };
}
