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
const SettingsLayout = lazy(() => import('./SettingsLayout').then((m) => ({ default: m.SettingsLayout })));

const SETTINGS_PATHS = [
  '/settings',
  '/settings/account',
  '/settings/models',
  '/settings/knowledge',
  '/settings/appearance',
  '/settings/voice',
  '/settings/update',
  '/settings/legal',
] as const;

const CONSOLE_PATHS = [
  '/console',
  '/console/analytics',
  '/console/roles',
  '/console/apis',
  '/console/prompts',
  '/console/tts',
  '/console/mail',
  '/console/announcements',
] as const;

export function AppRouter() {
  const token = useAuthStore((s) => s.token);
  const user = useAuthStore((s) => s.user);
  const initialized = useAuthStore((s) => s.initialized);
  const bootstrapError = useAuthStore((s) => s.bootstrapError);
  const bootstrap = useAuthStore((s) => s.bootstrap);
  const logout = useAuthStore((s) => s.logout);

  if (!initialized) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3.5 bg-background">
        <BrandLogo size="md" />
        <div className="flex items-center gap-2 text-xs font-medium text-on-surface-variant">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-primary" />
          <span>正在校验登录状态...</span>
        </div>
      </div>
    );
  }

  if (token && !user && bootstrapError) {
    return (
      <div className="flex h-full flex-col items-center justify-center bg-background p-6">
        <div className="flex w-full max-w-sm flex-col items-center gap-4 rounded-2xl border border-outline-variant bg-surface-container-lowest p-6 text-center shadow-subtle dark:bg-surface-container-low">
          <BrandLogo size="md" />
          <div className="space-y-1">
            <h1 className="font-headline text-sm font-semibold text-on-surface">连接服务暂时不可用</h1>
            <p className="text-xs leading-relaxed text-on-surface-variant">{bootstrapError}</p>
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
  const canAccessConsole = hasPermission(user, PERMISSIONS.CONSOLE_ACCESS);

  return (
    <BrowserRouter>
      <Suspense fallback={<div className="flex h-full items-center justify-center bg-background"><Loader2 className="h-5 w-5 animate-spin text-primary" /></div>}>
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
          {SETTINGS_PATHS.map((settingsPath) => (
            <Route
              key={settingsPath}
              path={settingsPath}
              element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />}
            />
          ))}
          {CONSOLE_PATHS.map((consolePath) => (
            <Route
              key={consolePath}
              path={consolePath}
              element={
                !isAuthenticated
                  ? <Navigate to="/login" replace />
                  : canAccessConsole
                    ? <SettingsLayout />
                    : <Navigate to="/settings" replace />
              }
            />
          ))}
          <Route path="*" element={<Navigate to={isAuthenticated ? '/' : '/login'} replace />} />
        </Routes>
      </Suspense>
    </BrowserRouter>
  );
}
