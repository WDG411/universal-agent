import { lazy, Suspense, type ReactNode } from 'react';
import { RequireAdmin, RequireAuth } from '@/features/auth/AuthGuard';

const LazyKnowledgeWorkspace = lazy(
  () => import('@/features/knowledge/KnowledgeWorkspace'),
);
const LazyConsoleWorkspace = lazy(
  () => import('@/features/console/ConsoleWorkspace'),
);
const LazyModelConfigWorkspace = lazy(
  () => import('@/features/console/ModelConfigWorkspace'),
);

function LazyRouteBoundary({ children }: { children: ReactNode }) {
  return (
    <Suspense
      fallback={
        <div className="flex min-h-screen items-center justify-center bg-slate-50 text-sm text-slate-500">
          正在加载页面
        </div>
      }
    >
      {children}
    </Suspense>
  );
}

export function KnowledgeRoute() {
  return (
    <RequireAuth>
      <LazyRouteBoundary>
        <LazyKnowledgeWorkspace />
      </LazyRouteBoundary>
    </RequireAuth>
  );
}

export function ModelsRoute() {
  return (
    <RequireAuth>
      <LazyRouteBoundary>
        <LazyModelConfigWorkspace />
      </LazyRouteBoundary>
    </RequireAuth>
  );
}

export function ConsoleRoute() {
  return (
    <RequireAdmin>
      <LazyRouteBoundary>
        <LazyConsoleWorkspace />
      </LazyRouteBoundary>
    </RequireAdmin>
  );
}
