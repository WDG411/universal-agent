// 监听移动端 visualViewport 与 window 尺寸变化，零延迟实时同步可见视口高度，紧贴软键盘弹起。

export function initVisualViewportSync(): () => void {
  if (typeof window === 'undefined') return () => {};

  const root = document.documentElement;
  const vv = window.visualViewport;

  const syncHeight = () => {
    const height = vv ? Math.min(window.innerHeight, Math.round(vv.height)) : window.innerHeight;
    if (height > 0) {
      root.style.setProperty('--app-viewport-height', `${height}px`);
    }
  };

  syncHeight();
  window.addEventListener('resize', syncHeight);
  window.addEventListener('orientationchange', syncHeight);
  vv?.addEventListener('resize', syncHeight);

  return () => {
    window.removeEventListener('resize', syncHeight);
    window.removeEventListener('orientationchange', syncHeight);
    vv?.removeEventListener('resize', syncHeight);
  };
}
