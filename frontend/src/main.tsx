// 浏览器入口。全局样式、主题同步与可视视口同步在挂载前完成初始化。

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from '@/app/App';
import { initThemeSync } from '@/shared/lib/theme';
import { initVisualViewportSync } from '@/shared/lib/visualViewport';
import '@/styles/globals.css';

initThemeSync();
initVisualViewportSync();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
