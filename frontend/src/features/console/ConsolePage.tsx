// 系统控制台视图：支持内嵌于 SettingsLayout（顶部横向子标签栏）或独立运行，按权限表动态过滤与懒加载模块。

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
    maxWidthClass: 'max-w-6xl px-3 py-4 sm:px-6 sm:py-6 lg:px-8',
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
    maxWidthClass: 'max-w-5xl px-3 py-4 sm:px-6 sm:py-6',
    Component: ApiManagement,
  },
  {
    key: 'prompts',
    to: '/console/prompts',
    label: '提示词管理',
    icon: FileText,
    permission: PERMISSIONS.SYSTEM_SETTINGS_WRITE,
    layout: 'scroll',
    maxWidthClass: 'max-w-6xl px-3 py-4 sm:px-6 sm:py-6',
    Component: PromptManagement,
  },
  {
    key: 'tts',
    to: '/console/tts',
    label: '语音引擎',
    icon: AudioLines,
    permission: PERMISSIONS.SYSTEM_SETTINGS_WRITE,
    layout: 'scroll',
    maxWidthClass: 'max-w-5xl px-3 py-4 sm:px-6 sm:py-6',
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
    <div className="flex min-h-48 items-center justify-center text-xs text-on-surface-variant">
      正在加载模块…
    </div>
  );
}

export function ConsolePage({ embedded = false }: { embedded?: boolean }) {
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

  const contentArea = allowedSections.length === 0 ? (
    <main className="flex min-h-0 min-w-0 flex-1 items-center justify-center bg-background p-6">
      <div className="flex max-w-sm flex-col items-center gap-2 rounded-2xl border border-outline-variant bg-surface-container-lowest px-6 py-8 text-center shadow-subtle dark:bg-surface-container-low">
        <ShieldAlert aria-hidden="true" className="size-8 text-outline" />
        <p className="font-headline text-sm font-semibold text-on-surface">暂无可访问的管理模块</p>
        <p className="text-xs text-on-surface-variant">当前账号尚未分配控制台子模块读权限，请联系管理员配置角色权限</p>
      </div>
    </main>
  ) : activeSection.layout === 'scroll' ? (
    <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
      <div className={cn('mx-auto', activeSection.maxWidthClass)}>
        <Suspense fallback={<ConsoleTabFallback />}>
          <ActiveComponent />
        </Suspense>
      </div>
    </main>
  ) : (
    <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-background">
      <div className={cn('mx-auto flex min-h-0 w-full flex-1 flex-col', activeSection.maxWidthClass)}>
        <Suspense fallback={<ConsoleTabFallback />}>
          <ActiveComponent />
        </Suspense>
      </div>
    </main>
  );

  if (embedded) {
    return (
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-background">
        {allowedSections.length > 0 && (
          <div className="shrink-0 border-b border-outline-variant bg-surface-container-lowest/80 px-3 py-2 sm:px-6 dark:bg-surface-container-low/80">
            <nav
              aria-label="控制台子模块"
              className="mx-auto flex max-w-6xl flex-nowrap items-center gap-1 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
            >
              {allowedSections.map(({ to, label, icon: Icon }) => (
                <NavLink
                  key={to}
                  to={to}
                  end
                  replace
                  state={location.state}
                  className={({ isActive }) => cn(
                    'inline-flex shrink-0 items-center gap-1.5 rounded-full px-3 py-1.5 text-xs font-medium whitespace-nowrap transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30',
                    isActive
                      ? 'bg-primary text-on-primary shadow-subtle'
                      : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
                  )}
                >
                  <Icon aria-hidden="true" className="size-3.5 shrink-0" />
                  {label}
                </NavLink>
              ))}
            </nav>
          </div>
        )}
        {contentArea}
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-background sm:flex-row">
      <aside
        aria-label="控制台侧栏"
        className="flex shrink-0 flex-col gap-2 border-b border-outline-variant bg-surface-container-low px-3 py-2.5 sm:w-60 sm:gap-4 sm:border-r sm:border-b-0 sm:px-4 sm:py-6"
      >
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => navigate(returnTo, { replace: true })}
            className="inline-flex shrink-0 cursor-pointer items-center gap-2 rounded-full px-2 py-1.5 text-[13px] font-medium text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
          >
            <ArrowLeft aria-hidden="true" className="size-4" />
            返回工作台
          </button>
          <span className="font-headline text-xs font-semibold text-on-surface-variant sm:hidden">系统控制台</span>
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
                'flex shrink-0 items-center gap-2 rounded-xl px-3 py-1.5 text-[13px] font-medium whitespace-nowrap transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30 sm:gap-2.5 sm:py-2',
                isActive
                  ? 'bg-primary/14 text-primary'
                  : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
              )}
            >
              <Icon aria-hidden="true" className="size-4 shrink-0" />
              {label}
            </NavLink>
          ))}
        </nav>
      </aside>

      {contentArea}
    </div>
  );
}
