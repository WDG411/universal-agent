// 监听移动端 visualViewport 变化，实时同步可见视口高度到 CSS 变量，避免软键盘遮挡底部输入框。

export function initVisualViewportSync(): () => void {
  if (typeof window === 'undefined') return () => {};

  const root = document.documentElement;
  const vv = window.visualViewport;

  const syncHeight = () => {
    const height = vv ? Math.round(vv.height) : window.innerHeight;
    if (height > 0) {
      root.style.setProperty('--app-viewport-height', `${height}px`);
    }
    // 软键盘弹起时部分移动端浏览器会平移可视视口，及时归零避免顶栏被顶出屏幕。
    if (vv && vv.offsetTop > 0) {
      window.scrollTo(0, 0);
    }
  };

  syncHeight();
  window.addEventListener('resize', syncHeight);
  window.addEventListener('orientationchange', syncHeight);
  vv?.addEventListener('resize', syncHeight);
  vv?.addEventListener('scroll', syncHeight);

  return () => {
    window.removeEventListener('resize', syncHeight);
    window.removeEventListener('orientationchange', syncHeight);
    vv?.removeEventListener('resize', syncHeight);
    vv?.removeEventListener('scroll', syncHeight);
  };
}
