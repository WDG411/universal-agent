// 组合应用提供器与路由，使授权页面和登录页共享全局错误处理。

import { AppProviders } from './providers';
import { AppRouter } from './router';

export function App() {
  return (
    <AppProviders>
      <AppRouter />
    </AppProviders>
  );
}
