// 建立查询缓存、错误边界和认证恢复流程。HTTP 401 通过共享回调清空当前账号的会话。

import { Component, useEffect, type ErrorInfo, type ReactNode } from 'react';  // 使用 React 的状态和生命周期能力。
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';  // 管理服务端数据缓存、查询和变更。
import { Toaster } from 'sonner';  // 向用户显示异步操作反馈。
import { useAuthStore } from '@/features/auth/store';  // 引入 @/features/auth/store 提供的能力。
import { setUnauthorizedHandler } from '@/shared/api/token';  // 引入 @/shared/api/token 提供的能力。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { clearWorkspaceSession } from './session';  // 引入 ./session 提供的能力。

// 通过写操作和通知进行定向失效。所有路由共享同一缓存实例。
const queryClient = new QueryClient({  // 计算或保存访问与失效服务端数据缓存。
  defaultOptions: {  // 提供 defaultOptions 的值或类型约束。
    queries: {  // 提供 queries 的值或类型约束。
      retry: false,  // 记录约束临时失败后的重试行为。
      refetchOnWindowFocus: false,  // 提供 refetchOnWindowFocus 的值或类型约束。
    },  // 结束或衔接当前声明、表达式或组件参数。
  },  // 结束或衔接当前声明、表达式或组件参数。
});  // 结束或衔接当前声明、表达式或组件参数。

interface ErrorBoundaryState {  // 定义 ErrorBoundaryState 所使用的字段或可选类型。
  error: Error | null;  // 提供 error 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

// 捕获 React 渲染错误，提供手动重试，同时支持开发热更新后的恢复。
class AppErrorBoundary extends Component<{ children: ReactNode }, ErrorBoundaryState> {  // 声明 AppErrorBoundary 的调用入口及其输入约定。
  state: ErrorBoundaryState = { error: null };  // 记录上一步的运行快照。

  private resetError = () => {  // 补全当前数据结构或表达式的这一项。
    this.setState({ error: null });  // 执行 this.setState，更新或消费当前数据。
  };  // 结束或衔接当前声明、表达式或组件参数。

  private handleHotUpdate = () => {  // 补全当前数据结构或表达式的这一项。
    if (this.state.error !== null) {  // 仅在当前条件满足时执行后续逻辑。
      this.resetError();  // 执行 this.resetError，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  };  // 结束或衔接当前声明、表达式或组件参数。

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {  // 补全当前数据结构或表达式的这一项。
    return { error };  // 返回这一分支计算出的对象。
  }  // 结束或衔接当前声明、表达式或组件参数。

  componentDidMount(): void {  // 执行 componentDidMount，更新或消费当前数据。
    import.meta.hot?.on('vite:afterUpdate', this.handleHotUpdate);  // 补全当前数据结构或表达式的这一项。
  }  // 结束或衔接当前声明、表达式或组件参数。

  componentWillUnmount(): void {  // 执行 componentWillUnmount，更新或消费当前数据。
    import.meta.hot?.off('vite:afterUpdate', this.handleHotUpdate);  // 补全当前数据结构或表达式的这一项。
  }  // 结束或衔接当前声明、表达式或组件参数。

  componentDidCatch(error: Error, info: ErrorInfo): void {  // 执行 componentDidCatch，更新或消费当前数据。
    console.error('React render error:', error, info.componentStack);  // 执行 console.error，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。

  render() {  // 执行 render，更新或消费当前数据。
    if (this.state.error) {  // 仅在当前条件满足时执行后续逻辑。
      return (  // 返回当前状态下的组件内容。
        <div className="flex h-full items-center justify-center bg-[#fbfbfb] p-6">{/* 用容器组织本组内容和布局。 */}
          <div className="w-full max-w-lg rounded-2xl border border-zinc-200 bg-white p-6 shadow-sm">{/* 用容器组织本组内容和布局。 */}
            <h2 className="mb-2 text-sm font-semibold text-zinc-950">页面渲染异常</h2>{/* 渲染 h2 组件或元素。 */}
            <pre className="mb-4 overflow-auto rounded-xl border border-red-200 bg-red-50/70 p-3 font-mono text-xs text-red-700 whitespace-pre-wrap">{/* 渲染 pre 组件或元素。 */}
              {this.state.error.message}{/* 将表达式计算的值放入当前界面区域。 */}
            </pre>{/* 结束 pre 对应的界面区域。 */}
            <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
              <Button size="sm" onClick={() => window.location.reload()}>{/* 渲染 Button 组件或元素。 */}
                重新加载工作台{/* 呈现当前控件的可见文本或子项。 */}
              </Button>{/* 结束 Button 对应的界面区域。 */}
              <Button size="sm" variant="outline" onClick={this.resetError}>{/* 渲染 Button 组件或元素。 */}
                重试渲染{/* 呈现当前控件的可见文本或子项。 */}
              </Button>{/* 结束 Button 对应的界面区域。 */}
            </div>{/* 结束 div 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </div>  // 结束 div 对应的界面区域。
      );  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
    return this.props.children;  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

interface AppProvidersProps {  // 定义 AppProvidersProps 所使用的字段或可选类型。
  children: ReactNode;  // 记录组件内部渲染的内容。
}  // 结束或衔接当前声明、表达式或组件参数。

export function AppProviders({ children }: AppProvidersProps) {  // 声明 AppProviders 的调用入口及其输入约定。
  useEffect(() => {  // 执行 useEffect，更新或消费当前数据。
    setUnauthorizedHandler(() => clearWorkspaceSession(queryClient));  // 执行 setUnauthorizedHandler，更新或消费当前数据。
    void useAuthStore.getState().bootstrap();  // 补全当前数据结构或表达式的这一项。

    return () => {  // 以当前分支的结果结束本步骤。
      setUnauthorizedHandler(null);  // 执行 setUnauthorizedHandler，更新或消费当前数据。
    };  // 结束或衔接当前声明、表达式或组件参数。
  }, []);  // 补全当前数据结构或表达式的这一项。

  return (  // 返回当前状态下的组件内容。
    <AppErrorBoundary>{/* 渲染 AppErrorBoundary 组件或元素。 */}
      <QueryClientProvider client={queryClient}>{/* 渲染 QueryClientProvider 组件或元素。 */}
        {children}{/* 将表达式计算的值放入当前界面区域。 */}
        <Toaster position="top-center" richColors />{/* 渲染 Toaster 组件或元素。 */}
      </QueryClientProvider>{/* 结束 QueryClientProvider 对应的界面区域。 */}
    </AppErrorBoundary>  // 结束 AppErrorBoundary 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
