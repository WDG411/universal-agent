// 统一设置中心外壳（对齐 Stitch web_3 规范）：顶部返回栏 + 主题切换，左侧按「账户 / 应用 / 语音 / 关于」分组导航，支持内嵌系统控制台。

import { lazy, Suspense, type ComponentType } from 'react';
import {
  ArrowLeft,
  Boxes,
  Database,
  FileCheck2,
  Mic,
  Palette,
  RefreshCw,
  ShieldCheck,
  UserCircle2,
} from 'lucide-react';
import { useQueryClient } from '@tanstack/react-query';
import { matchPath, NavLink, useLocation, useNavigate, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ModelSettingsTab } from '@/features/models/ModelSettings';
import { logoutAuthSession } from '@/shared/api/token';
import { ThemeToggleButton } from '@/shared/components/ui/ThemeToggleButton';
import { cn } from '@/shared/lib/cn';
import { clearWorkspaceSession } from './session';
import {
  AccountSettingsPanel,
  AppearanceSettingsPanel,
  LegalSettingsPanel,
  UpdateSettingsPanel,
} from './SettingsPanels';

const ModelSettings = lazy(() =>
  import('@/features/models/ModelSettings').then((m) => ({ default: m.ModelSettings })),
);
const KnowledgeSettings = lazy(() =>
  import('@/features/knowledge/KnowledgeSettings').then((m) => ({ default: m.KnowledgeSettings })),
);
const VoiceSettings = lazy(() =>
  import('@/features/conversations/voice/VoiceSettings').then((m) => ({ default: m.VoiceSettings })),
);
const ConsolePage = lazy(() =>
  import('@/features/console/ConsolePage').then((m) => ({ default: m.ConsolePage })),
);

interface NavEntry {
  key: string;
  to: string;
  label: string;
  icon: ComponentType<{ className?: string }>;
  matchPaths: string[];
}

interface NavGroup {
  title: string;
  items: NavEntry[];
}

const settingsFallback = (
  <div className="flex flex-1 items-center justify-center py-12 text-xs text-on-surface-variant">
    正在加载设置页面…
  </div>
);

export function SettingsLayout() {
  const navigate = useNavigate();
  const location = useLocation();
  const queryClient = useQueryClient();
  const [params, setParams] = useSearchParams();
  const user = useAuthStore((state) => state.user);
  const canAccessConsole = hasPermission(user, PERMISSIONS.CONSOLE_ACCESS);
  const state = location.state as { returnTo?: string } | null;
  const returnTo = state?.returnTo ?? '/';
  const selected = params.get('tab');
  const tab: ModelSettingsTab = selected === 'models' || selected === 'roles' ? selected : 'platforms';

  const pathname = location.pathname;
  const isConsoleRoute = pathname === '/console' || pathname.startsWith('/console/');
  const isAccountPage = Boolean(matchPath('/settings/account', pathname));
  const isKnowledgePage = Boolean(matchPath('/settings/knowledge', pathname));
  const isAppearancePage = Boolean(matchPath('/settings/appearance', pathname));
  const isVoicePage = Boolean(matchPath('/settings/voice', pathname));
  const isUpdatePage = Boolean(matchPath('/settings/update', pathname));
  const isLegalPage = Boolean(matchPath('/settings/legal', pathname));

  const navGroups: NavGroup[] = [
    {
      title: '账户',
      items: [
        {
          key: 'account',
          to: '/settings/account',
          label: '账号与登录',
          icon: UserCircle2,
          matchPaths: ['/settings/account'],
        },
        ...(canAccessConsole
          ? [{
              key: 'console',
              to: '/console',
              label: '系统控制台',
              icon: ShieldCheck,
              matchPaths: ['/console', '/console/*'],
            }]
          : []),
      ],
    },
    {
      title: '应用',
      items: [
        {
          key: 'models',
          to: '/settings',
          label: '模型控制台',
          icon: Boxes,
          matchPaths: ['/settings', '/settings/models'],
        },
        {
          key: 'knowledge',
          to: '/settings/knowledge',
          label: '知识库解析',
          icon: Database,
          matchPaths: ['/settings/knowledge'],
        },
        {
          key: 'appearance',
          to: '/settings/appearance',
          label: '外观与主题',
          icon: Palette,
          matchPaths: ['/settings/appearance'],
        },
      ],
    },
    {
      title: '语音',
      items: [
        {
          key: 'voice',
          to: '/settings/voice',
          label: '语音与音色',
          icon: Mic,
          matchPaths: ['/settings/voice'],
        },
      ],
    },
    {
      title: '关于',
      items: [
        {
          key: 'update',
          to: '/settings/update',
          label: '版本与更新',
          icon: RefreshCw,
          matchPaths: ['/settings/update'],
        },
        {
          key: 'legal',
          to: '/settings/legal',
          label: '隐私与条款',
          icon: FileCheck2,
          matchPaths: ['/settings/legal'],
        },
      ],
    },
  ];

  function setTab(nextTab: ModelSettingsTab) {
    const nextParams = new URLSearchParams(params);
    if (nextTab === 'platforms') nextParams.delete('tab');
    else nextParams.set('tab', nextTab);
    setParams(nextParams, { replace: true, state: location.state, preventScrollReset: true });
  }

  async function handleLogout() {
    try {
      await logoutAuthSession();
    } catch (error) {
      toast.error(error instanceof Error ? error.message : '退出失败');
      return;
    }
    clearWorkspaceSession(queryClient);
    navigate('/login', { replace: true });
  }

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-background text-on-surface">
      {/* 统一顶栏：← 返回 | 设置 | 主题切换 */}
      <header className="flex h-14 shrink-0 items-center justify-between gap-3 border-b border-outline-variant bg-surface-container-lowest/90 px-4 backdrop-blur-md sm:px-6 dark:bg-surface-container-low/90">
        <button
          type="button"
          onClick={() => navigate(returnTo, { replace: true })}
          className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-full px-2.5 py-1.5 text-[13px] font-medium text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
        >
          <ArrowLeft aria-hidden="true" className="size-4" />
          <span>返回工作台</span>
        </button>
        <h1 className="font-headline text-[15px] font-semibold tracking-tight text-on-surface">
          {isConsoleRoute ? '系统控制台' : '设置'}
        </h1>
        <ThemeToggleButton className="size-8" />
      </header>

      <div className="flex min-h-0 flex-1 flex-col overflow-hidden md:flex-row">
        {/* 左侧分组导航（移动端为紧凑横向滑动胶囊栏） */}
        <aside
          aria-label="设置导航"
          className="flex shrink-0 flex-col border-b border-outline-variant bg-surface-container-low px-3 py-2.5 md:w-64 md:border-r md:border-b-0 md:px-4 md:py-5 md:overflow-y-auto"
        >
          <nav
            aria-label="设置菜单"
            className="flex flex-nowrap gap-1 overflow-x-auto pb-0.5 [scrollbar-width:none] md:flex-col md:gap-5 md:overflow-visible md:pb-0 [&::-webkit-scrollbar]:hidden"
          >
            {navGroups.map((group) => (
              <div key={group.title} className="flex shrink-0 items-center gap-1 md:flex-col md:items-stretch md:gap-1">
                <div className="hidden px-3 pb-1 text-[11px] font-semibold tracking-wider text-on-surface-variant/75 md:block">
                  {group.title}
                </div>
                {group.items.map(({ key, to, label, icon: Icon, matchPaths }) => {
                  const isActive = matchPaths.some((pattern) => Boolean(matchPath({ path: pattern, end: !pattern.endsWith('*') }, pathname)));
                  return (
                    <NavLink
                      key={key}
                      to={to}
                      replace
                      state={location.state}
                      className={cn(
                        'flex shrink-0 items-center gap-2 rounded-xl px-3 py-1.5 text-[13px] font-medium whitespace-nowrap transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30 md:gap-2.5 md:py-2',
                        isActive
                          ? 'bg-primary/14 text-primary shadow-subtle'
                          : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
                      )}
                    >
                      <Icon aria-hidden="true" className="size-4 shrink-0" />
                      <span>{label}</span>
                    </NavLink>
                  );
                })}
              </div>
            ))}
          </nav>
        </aside>

        {/* 主内容区 */}
        {isConsoleRoute ? (
          <Suspense fallback={settingsFallback}>
            <ConsolePage embedded />
          </Suspense>
        ) : isAccountPage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-3 py-4 sm:px-6 sm:py-7">
              <AccountSettingsPanel onLogout={() => void handleLogout()} />
            </div>
          </main>
        ) : isKnowledgePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-5xl px-3 py-4 sm:px-6 sm:py-7">
              <Suspense fallback={settingsFallback}>
                <KnowledgeSettings />
              </Suspense>
            </div>
          </main>
        ) : isAppearancePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-3 py-4 sm:px-6 sm:py-7">
              <AppearanceSettingsPanel />
            </div>
          </main>
        ) : isVoicePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-5xl px-3 py-4 sm:px-6 sm:py-7">
              {user && (
                <Suspense fallback={settingsFallback}>
                  <VoiceSettings
                    key={user.id}
                    accountId={user.id}
                    onOpenModels={() => navigate('/settings?tab=models', {
                      replace: true, state: location.state,
                    })}
                  />
                </Suspense>
              )}
            </div>
          </main>
        ) : isUpdatePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-3 py-4 sm:px-6 sm:py-7">
              <UpdateSettingsPanel />
            </div>
          </main>
        ) : isLegalPage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-3 py-4 sm:px-6 sm:py-7">
              <LegalSettingsPanel />
            </div>
          </main>
        ) : (
          <Suspense fallback={settingsFallback}>
            <ModelSettings tab={tab} onTabChange={setTab} />
          </Suspense>
        )}
      </div>
    </div>
  );
}
