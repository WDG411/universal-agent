// 控制台独立于会话侧栏。桌面端左侧导航、移动端顶部横向滑动菜单，按权限表驱动动态过滤与渲染。

import { lazy, Suspense, type ComponentType } from 'react';
import { ArrowLeft, AudioLines, BarChart3, FileText, Mail, Megaphone, Plug, Shield, ShieldAlert, Users } from 'lucide-react';
import { matchPath, Navigate, NavLink, useLocation, useNavigate } from 'react-router-dom';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import { cn } from '@/shared/lib/cn';

const AnalyticsDashboard = lazy(() =>
  import('./AnalyticsDashboard').then((m) => ({ default: m.AnalyticsDashboard })),
);
const AnnouncementManagement = lazy(() =>
  import('./AnnouncementManagement').then((m) => ({ default: m.AnnouncementManagement })),
);
const ApiManagement = lazy(() =>
  import('./ApiManagement').then((m) => ({ default: m.ApiManagement })),
);
const MailManagement = lazy(() =>
  import('./MailManagement').then((m) => ({ default: m.MailManagement })),
);
const PromptManagement = lazy(() =>
  import('./PromptManagement').then((m) => ({ default: m.PromptManagement })),
);
const RoleManagement = lazy(() =>
  import('./RoleManagement').then((m) => ({ default: m.RoleManagement })),
);
const TtsEngineManagement = lazy(() =>
  import('./TtsEngineManagement').then((m) => ({ default: m.TtsEngineManagement })),
);
const UserManagement = lazy(() =>
  import('./UserManagement').then((m) => ({ default: m.UserManagement })),
);

type ConsolePermission = (typeof PERMISSIONS)[keyof typeof PERMISSIONS];

interface ConsoleSection {
  key: string;
  to: string;
  label: string;
  icon: ComponentType<{ className?: string }>;
  permission: ConsolePermission;
  layout: 'scroll' | 'table';
  maxWidthClass: string;
  Component: ComponentType;
}

const SECTIONS: readonly ConsoleSection[] = [
  {
    key: 'analytics',
    to: '/console/analytics',
    label: '数据大屏',
    icon: BarChart3,
    permission: PERMISSIONS.CONSOLE_ANALYTICS_READ,
    layout: 'scroll',
    maxWidthClass: 'max-w-6xl px-3 py-4 sm:px-6 sm:py-7 lg:px-8',
    Component: AnalyticsDashboard,
  },
  {
    key: 'users',
    to: '/console',
    label: '用户管理',
    icon: Users,
    permission: PERMISSIONS.CONSOLE_USERS_READ,
    layout: 'table',
    maxWidthClass: 'max-w-5xl px-2.5 py-2.5 sm:px-6 sm:py-5 lg:px-8',
    Component: UserManagement,
  },
  {
    key: 'roles',
    to: '/console/roles',
    label: '角色管理',
    icon: Shield,
    permission: PERMISSIONS.CONSOLE_ROLES_READ,
    layout: 'table',
    maxWidthClass: 'max-w-5xl px-2.5 py-2.5 sm:px-6 sm:py-5 lg:px-8',
    Component: RoleManagement,
  },
  {
    key: 'apis',
    to: '/console/apis',
    label: '接口管理',
    icon: Plug,
    permission: PERMISSIONS.CONSOLE_APIS_READ,
    layout: 'scroll',
    maxWidthClass: 'max-w-5xl px-3 py-4 sm:px-6 sm:py-8',
    Component: ApiManagement,
  },
  {
    key: 'prompts',
    to: '/console/prompts',
    label: '提示词管理',
    icon: FileText,
    permission: PERMISSIONS.SYSTEM_SETTINGS_WRITE,
    layout: 'scroll',
    maxWidthClass: 'max-w-6xl px-3 py-4 sm:px-6 sm:py-8',
    Component: PromptManagement,
  },
  {
    key: 'tts',
    to: '/console/tts',
    label: '语音引擎',
    icon: AudioLines,
    permission: PERMISSIONS.SYSTEM_SETTINGS_WRITE,
    layout: 'scroll',
    maxWidthClass: 'max-w-5xl px-3 py-4 sm:px-6 sm:py-8',
    Component: TtsEngineManagement,
  },
  {
    key: 'mail',
    to: '/console/mail',
    label: '邮箱管理',
    icon: Mail,
    permission: PERMISSIONS.CONSOLE_MAIL_READ,
    layout: 'table',
    maxWidthClass: 'max-w-5xl px-2.5 py-2.5 sm:px-6 sm:py-5 lg:px-8',
    Component: MailManagement,
  },
  {
    key: 'announcements',
    to: '/console/announcements',
    label: '公告管理',
    icon: Megaphone,
    permission: PERMISSIONS.CONSOLE_ANNOUNCEMENTS_READ,
    layout: 'table',
    maxWidthClass: 'max-w-5xl px-2.5 py-2.5 sm:px-6 sm:py-5 lg:px-8',
    Component: AnnouncementManagement,
  },
];

function ConsoleTabFallback() {
  return (
    <div className="flex min-h-48 items-center justify-center text-xs text-[#64748B]">
      正在加载模块…
    </div>
  );
}

export function ConsolePage() {
  const navigate = useNavigate();
  const location = useLocation();
  const user = useAuthStore((s) => s.user);
  const state = location.state as { returnTo?: string } | null;
  const returnTo = state?.returnTo ?? '/';

  const allowedSections = SECTIONS.filter((section) => hasPermission(user, section.permission));
  const activeSection =
    SECTIONS.find((section) => Boolean(matchPath({ path: section.to, end: true }, location.pathname)))
    ?? SECTIONS[1];
  const currentAllowed = allowedSections.some((section) => section.key === activeSection.key);

  if (!currentAllowed && allowedSections.length > 0) {
    return <Navigate to={allowedSections[0].to} replace state={location.state} />;
  }

  const ActiveComponent = activeSection.Component;

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-[#F8FAFC] sm:flex-row">
      <aside
        aria-label="控制台侧栏"
        className="flex shrink-0 flex-col gap-2 border-b border-[#E2E8F0] bg-white px-3 py-2.5 sm:w-60 sm:gap-4 sm:border-r sm:border-b-0 sm:bg-[#F8FAFC] sm:px-4 sm:py-6"
      >
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => navigate(returnTo, { replace: true })}
            className="inline-flex shrink-0 cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 text-[13px] font-medium text-[#475569] transition-colors hover:bg-[#F1F5F9] hover:text-[#0F172A] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30"
          >
            <ArrowLeft aria-hidden="true" className="size-4" />
            返回工作台
          </button>
          <span className="text-xs font-semibold text-[#64748B] sm:hidden">系统控制台</span>
        </div>

        <nav
          aria-label="控制台菜单"
          className="flex flex-nowrap gap-1 overflow-x-auto pb-0.5 [scrollbar-width:none] sm:flex-col sm:overflow-visible sm:pb-0 [&::-webkit-scrollbar]:hidden"
        >
          {allowedSections.map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              end
              replace
              state={location.state}
              className={({ isActive }) => cn(
                'flex shrink-0 items-center gap-2 rounded-lg px-3 py-1.5 text-[13px] font-medium whitespace-nowrap transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 sm:gap-2.5 sm:py-2',
                isActive
                  ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                  : 'text-[#475569] hover:bg-[#F1F5F9] hover:text-[#0F172A]',
              )}
            >
              <Icon aria-hidden="true" className="size-4 shrink-0" />
              {label}
            </NavLink>
          ))}
        </nav>
      </aside>

      {allowedSections.length === 0 ? (
        <main className="flex min-h-0 min-w-0 flex-1 items-center justify-center bg-[#F8FAFC] p-6">
          <div className="flex max-w-sm flex-col items-center gap-2 rounded-xl border border-[#E2E8F0] bg-white px-6 py-8 text-center">
            <ShieldAlert aria-hidden="true" className="size-8 text-[#94A3B8]" />
            <p className="text-sm font-medium text-[#0F172A]">暂无可访问的管理模块</p>
            <p className="text-xs text-[#64748B]">当前账号尚未分配控制台子模块读权限，请联系管理员配置角色权限</p>
          </div>
        </main>
      ) : activeSection.layout === 'scroll' ? (
        <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#F8FAFC]">
          <div className={cn('mx-auto', activeSection.maxWidthClass)}>
            <Suspense fallback={<ConsoleTabFallback />}>
              <ActiveComponent />
            </Suspense>
          </div>
        </main>
      ) : (
        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[#F8FAFC]">
          <div className={cn('mx-auto flex min-h-0 w-full flex-1 flex-col', activeSection.maxWidthClass)}>
            <Suspense fallback={<ConsoleTabFallback />}>
              <ActiveComponent />
            </Suspense>
          </div>
        </main>
      )}
    </div>
  );
}
