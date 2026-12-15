// 建立查询缓存、错误边界、认证恢复、跨标签页身份同步、主题同步与全局前端版本更新推送。

import { Component, useEffect, type ErrorInfo, type ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { Toaster } from 'sonner';
import { useAuthStore } from '@/features/auth/store';
import {
  setSessionChangedHandler,
  setUnauthorizedHandler,
  subscribeCrossTabSession,
} from '@/shared/api/token';
import { Button } from '@/shared/components/ui/Button';
import { useThemeStore } from '@/shared/lib/theme';
import { initFrontendUpdateWatcher } from '@/shared/lib/versionCheck';
import { clearWorkspaceSession, switchWorkspaceSession } from './session';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: false,
      refetchOnWindowFocus: false,
      staleTime: 30_000,
    },
  },
});

interface ErrorBoundaryState {
  error: Error | null;
}

class AppErrorBoundary extends Component<{ children: ReactNode }, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  private resetError = () => {
    this.setState({ error: null });
  };

  private handleHotUpdate = () => {
    if (this.state.error !== null) {
      this.resetError();
    }
  };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidMount(): void {
    import.meta.hot?.on('vite:afterUpdate', this.handleHotUpdate);
  }

  componentWillUnmount(): void {
    import.meta.hot?.off('vite:afterUpdate', this.handleHotUpdate);
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error('React render error:', error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-full items-center justify-center bg-background p-6">
          <div className="w-full max-w-lg rounded-2xl border border-outline-variant bg-surface-container-lowest p-6 shadow-subtle dark:bg-surface-container-low">
            <h2 className="mb-2 font-headline text-sm font-semibold text-on-surface">页面渲染异常</h2>
            <pre className="mb-4 overflow-auto rounded-xl border border-error/25 bg-error-container/50 p-3 font-mono text-xs text-on-error-container whitespace-pre-wrap">
              {this.state.error.message}
            </pre>
            <div className="flex items-center gap-2">
              <Button size="sm" onClick={() => window.location.reload()}>
                重新加载工作台
              </Button>
              <Button size="sm" variant="outline" onClick={this.resetError}>
                重试渲染
              </Button>
            </div>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

interface AppProvidersProps {
  children: ReactNode;
}

export function AppProviders({ children }: AppProvidersProps) {
  const resolvedTheme = useThemeStore((s) => s.resolved);

  useEffect(() => {
    setUnauthorizedHandler(() => clearWorkspaceSession(queryClient));
    setSessionChangedHandler((nextToken) => {
      void switchWorkspaceSession(queryClient, nextToken);
    });
    const unsubscribeStorage = subscribeCrossTabSession();
    const stopUpdateWatcher = initFrontendUpdateWatcher();
    void useAuthStore.getState().bootstrap();

    return () => {
      stopUpdateWatcher();
      unsubscribeStorage();
      setSessionChangedHandler(null);
      setUnauthorizedHandler(null);
    };
  }, []);

  return (
    <AppErrorBoundary>
      <QueryClientProvider client={queryClient}>
        {children}
        <Toaster
          theme={resolvedTheme}
          position="top-center"
          toastOptions={{
            classNames: {
              toast:
                '!w-fit !min-w-0 !max-w-[90vw] !mx-auto !justify-center !items-center !gap-2 !px-4 !py-2.5 !rounded-xl !border !border-outline-variant !bg-surface-container-lowest dark:!bg-surface-container-low !text-on-surface !shadow-float',
              title: '!text-center !text-[13px] !font-medium !leading-snug',
              description: '!text-center !text-xs !text-on-surface-variant',
              icon: '!m-0 !shrink-0',
              actionButton: '!bg-primary !text-on-primary !rounded-full !px-3 !py-1 !text-xs !font-medium hover:!bg-primary-container',
            },
          }}
        />
      </QueryClientProvider>
    </AppErrorBoundary>
  );
}
