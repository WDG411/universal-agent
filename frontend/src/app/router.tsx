import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import { AuthPage } from '@/features/auth/components/AuthPage';
import { useAuthStore } from '@/features/auth/store';
import { AppLayout } from './AppLayout';

export function AppRouter() {
  const token = useAuthStore((s) => s.token);
  const user = useAuthStore((s) => s.user);
  const initialized = useAuthStore((s) => s.initialized);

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
