// 统一登录和工作区的浏览器路由。认证恢复结束后再做跳转，避免刷新出现错误页面。

import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';  // 匹配路由并处理页面导航。
import { Loader2 } from 'lucide-react';  // 启动鉴权过渡旋转图标。
import { AuthPage } from '@/features/auth/components/AuthPage';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { ConsolePage } from '@/features/console/ConsolePage';  // 引入 @/features/auth/components/AuthPage 提供的能力。
import { useAuthStore } from '@/features/auth/store';  // 引入 @/features/auth/store 提供的能力。
import { BrandLogo } from '@/shared/components/ui/BrandLogo';  // 复用统一品牌标识。
import { AppLayout } from './AppLayout';  // 引入 ./AppLayout 提供的能力。
import { SettingsLayout } from './SettingsLayout';  // 引入 ./SettingsLayout 提供的能力。

export function AppRouter() {  // 声明 AppRouter 的调用入口及其输入约定。
  const token = useAuthStore((s) => s.token);  // 从 Hook 取得并跟踪登录后的访问令牌。
  const user = useAuthStore((s) => s.user);  // 从 Hook 取得并跟踪 user。
  const initialized = useAuthStore((s) => s.initialized);  // 从 Hook 取得并跟踪 initialized。

  // 启动时先核验持久化身份，避免在认证未返回时错误跳转。
  if (!initialized) {  // 仅在当前条件满足时执行后续逻辑。
    return (  // 返回当前状态下的组件内容。
      <div className="flex h-full flex-col items-center justify-center gap-3.5 bg-[#f8fafc]">{/* 用容器组织本组内容和布局。 */}
        <BrandLogo size="md" />
        <div className="flex items-center gap-2 text-xs font-medium text-slate-500">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-blue-600" />
          <span>正在校验登录状态...</span>
        </div>
      </div>  // 结束 div 对应的界面区域。
    );  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const isAuthenticated = Boolean(token && user);  // 计算或保存 isAuthenticated。

  return (  // 返回当前状态下的组件内容。
    <BrowserRouter>{/* 渲染 BrowserRouter 组件或元素。 */}
      <Routes>{/* 渲染 Routes 组件或元素。 */}
        <Route /* 渲染 Route 组件或元素。 */
          path="/login" /* 提供 path 的值或类型约束。 */
          element={isAuthenticated ? <Navigate to="/" replace /> : <AuthPage />} /* 提供 element 的值或类型约束。 */
        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <Route /* 渲染 Route 组件或元素。 */
          path="/" /* 提供 path 的值或类型约束。 */
          element={isAuthenticated ? <AppLayout /> : <Navigate to="/login" replace />} /* 提供 element 的值或类型约束。 */
        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <Route /* 渲染 Route 组件或元素。 */
          path="/threads/:threadId" /* 提供 path 的值或类型约束。 */
          element={isAuthenticated ? <AppLayout /> : <Navigate to="/login" replace />} /* 提供 element 的值或类型约束。 */
        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <Route /* 渲染 Route 组件或元素。 */
          path="/knowledge" /* 提供 path 的值或类型约束。 */
          element={isAuthenticated ? <AppLayout /> : <Navigate to="/login" replace />} /* 提供 element 的值或类型约束。 */
        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        {/* 独立设置路由复用鉴权，进入后无需加载会话列表与知识库连接。 */}
        <Route path="/settings" element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />} />
        <Route path="/settings/knowledge" element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />} />
        <Route path="/settings/voice" element={isAuthenticated ? <SettingsLayout /> : <Navigate to="/login" replace />} />
        {['/console', '/console/roles', '/console/apis', '/console/announcements'].map((consolePath) => (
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
        <Route path="*" element={<Navigate to={isAuthenticated ? '/' : '/login'} replace />} />{/* 渲染 Route 组件或元素。 */}
      </Routes>{/* 结束 Routes 对应的界面区域。 */}
    </BrowserRouter>  // 结束 BrowserRouter 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
