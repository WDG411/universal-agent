// 统一登录和工作区的浏览器路由。认证恢复结束后再做跳转，避免刷新出现错误页面。

import { lazy, Suspense } from 'react';
import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import { Loader2 } from 'lucide-react';
import { AuthPage } from '@/features/auth/components/AuthPage';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
const ConsolePage = lazy(() => import('@/features/console/ConsolePage').then((m) => ({ default: m.ConsolePage })));
import { useAuthStore } from '@/features/auth/store';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { AppLayout } from './AppLayout';
const SettingsLayout = lazy(() => import('./SettingsLayout').then((m) => ({ default: m.SettingsLayout })));

export function AppRouter() {
  const token = useAuthStore((s) => s.token);
  const user = useAuthStore((s) => s.user);
  const initialized = useAuthStore((s) => s.initialized);

  if (!initialized) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3.5 bg-[#f8fafc]">
        <BrandLogo size="md" />
        <div className="flex items-center gap-2 text-xs font-medium text-slate-500">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-blue-600" />
          <span>正在校验登录状态...</span>
        </div>
      </div>
    );
  }

  const isAuthenticated = Boolean(token && user);

  return (
    <BrowserRouter>
      <Suspense fallback={<div className="flex h-full items-center justify-center bg-[#f8fafc]"><Loader2 className="h-5 w-5 animate-spin text-blue-600" /></div>}>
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
        <Route path="/settings" element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />} />
        <Route path="/settings/knowledge" element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />} />
        <Route path="/settings/voice" element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />} />
        {['/console', '/console/analytics', '/console/roles', '/console/apis', '/console/prompts', '/console/mail', '/console/announcements'].map((consolePath) => (
          <Route
            key={consolePath}
            path={consolePath}
            element={
              !isAuthenticated
                ? <Navigate to="/login" replace />
                : hasPermission(user, PERMISSIONS.CONSOLE_ACCESS)
                  ? <ConsolePage />
                  : <Navigate to="/" replace />
            }
          />
        ))}
        <Route path="*" element={<Navigate to={isAuthenticated ? '/' : '/login'} replace />} />
      </Routes>
      </Suspense>
    </BrowserRouter>
  );
}
