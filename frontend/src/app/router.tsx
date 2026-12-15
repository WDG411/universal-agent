// 统一登录和工作区的浏览器路由。认证恢复结束后再做跳转，避免刷新出现错误页面。

import { lazy, Suspense } from 'react';
import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import { Loader2 } from 'lucide-react';
import { AuthPage } from '@/features/auth/components/AuthPage';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { Button } from '@/shared/components/ui/Button';

const AppLayout = lazy(() => import('./AppLayout').then((m) => ({ default: m.AppLayout })));
const ConsolePage = lazy(() => import('@/features/console/ConsolePage').then((m) => ({ default: m.ConsolePage })));
const SettingsLayout = lazy(() => import('./SettingsLayout').then((m) => ({ default: m.SettingsLayout })));

export function AppRouter() {
  const token = useAuthStore((s) => s.token);
  const user = useAuthStore((s) => s.user);
  const initialized = useAuthStore((s) => s.initialized);
  const bootstrapError = useAuthStore((s) => s.bootstrapError);
  const bootstrap = useAuthStore((s) => s.bootstrap);
  const logout = useAuthStore((s) => s.logout);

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

  if (token && !user && bootstrapError) {
    return (
      <div className="flex h-full flex-col items-center justify-center bg-[#f8fafc] p-6">
        <div className="flex w-full max-w-sm flex-col items-center gap-4 rounded-2xl border border-slate-200 bg-white p-6 text-center shadow-sm">
          <BrandLogo size="md" />
          <div className="space-y-1">
            <h1 className="text-sm font-semibold text-slate-900">连接服务暂时不可用</h1>
            <p className="text-xs leading-relaxed text-slate-500">{bootstrapError}</p>
          </div>
          <div className="flex w-full items-center justify-center gap-2 pt-1">
            <Button size="sm" onClick={() => void bootstrap()}>
              重新连接
            </Button>
            <Button size="sm" variant="outline" onClick={() => logout()}>
              返回登录
            </Button>
          </div>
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
        {['/console', '/console/analytics', '/console/roles', '/console/apis', '/console/prompts', '/console/tts', '/console/mail', '/console/announcements'].map((consolePath) => (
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
