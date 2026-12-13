// 浏览器入口。全局样式与 React 应用通过 HTML 的根节点装配。

import { StrictMode } from 'react';  // 使用 React 的状态和生命周期能力。
import { createRoot } from 'react-dom/client';  // 用 React 根节点挂载页面。
import { App } from '@/app/App';  // 引入 @/app/App 提供的能力。
import { initVisualViewportSync } from '@/shared/lib/visualViewport';
import '@/styles/globals.css';  // 引入 @/styles/globals.css 提供的能力。

initVisualViewportSync();

createRoot(document.getElementById('root')!).render(  // 执行 createRoot，更新或消费当前数据。
  <StrictMode>{/* 渲染 StrictMode 组件或元素。 */}
    <App />{/* 渲染 App 组件或元素。 */}
  </StrictMode>,  // 结束 StrictMode 对应的界面区域。
);  // 结束或衔接当前声明、表达式或组件参数。
