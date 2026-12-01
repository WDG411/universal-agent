// 统一登录和工作区的浏览器路由。认证恢复结束后再做跳转，避免刷新出现错误页面。

import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import { AuthPage } from '@/features/auth/components/AuthPage';
import { useAuthStore } from '@/features/auth/store';
import { AppLayout } from './AppLayout';

export function AppRouter() {
  const token = useAuthStore((s) => s.token);
  const user = useAuthStore((s) => s.user);
  const initialized = useAuthStore((s) => s.initialized);

  // 启动时先核验持久化身份，避免在认证未返回时错误跳转。
  if (!initialized) {
    return (
      <div className="flex h-full items-center justify-center bg-[#fbfbfb] text-xs text-zinc-500">
        正在校验登录状态...
      </div>
    );
  }

  const isAuthenticated = Boolean(token && user);

  return (
    <BrowserRouter>
      <Routes>
        <Route
          path="/login"
          element={isAuthenticated ? <Navigate to="/" replace /> : <AuthPage />}
        />
        <Route
          path="/"
          element={isAuthenticated ? <AppLayout /> : <Navigate to="/login" replace />}
        />
        <Route
          path="/threads/:threadId"
          element={isAuthenticated ? <AppLayout /> : <Navigate to="/login" replace />}
        />
        <Route
          path="/knowledge"
          element={isAuthenticated ? <AppLayout /> : <Navigate to="/login" replace />}
        />
        <Route path="*" element={<Navigate to={isAuthenticated ? '/' : '/login'} replace />} />
      </Routes>
    </BrowserRouter>
  );
}
