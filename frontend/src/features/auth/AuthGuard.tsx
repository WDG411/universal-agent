import { useEffect, type ReactNode } from 'react';
import { Navigate, useLocation } from 'react-router-dom';
import { fetchCurrentUser } from './authApi';
import { useAuthStore } from './authStore';

interface GuardProps {
  children: ReactNode;
}

export function RequireAuth({ children }: GuardProps) {
  const accessToken = useAuthStore((state) => state.accessToken);
  const updateUser = useAuthStore((state) => state.updateUser);
  const location = useLocation();

  useEffect(() => {
    if (!accessToken) {
      return;
    }
    let cancelled = false;
    void fetchCurrentUser()
      .then((freshUser) => {
        if (!cancelled && freshUser) {
          updateUser(freshUser);
        }
      })
      .catch(() => {
        // 401 已由全局 http 拦截器处理，此处忽略瞬态网络错误
      });
    return () => {
      cancelled = true;
    };
  }, [accessToken, updateUser]);

  if (!accessToken) {
    return <Navigate to="/login" state={{ from: location.pathname }} replace />;
  }

  return <>{children}</>;
}

export function RequireAdmin({ children }: GuardProps) {
  const accessToken = useAuthStore((state) => state.accessToken);
  const role = useAuthStore((state) => state.user?.role);
  const location = useLocation();

  if (!accessToken) {
    return <Navigate to="/login" state={{ from: location.pathname }} replace />;
  }

  if (role !== 'admin') {
    return <Navigate to="/" replace />;
  }

  return <>{children}</>;
}
