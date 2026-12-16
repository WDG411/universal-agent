// 统一设置中心外壳（对齐 Stitch Web — 设置规范）：顶部返回栏 + 主题切换，左侧按「账户 / 应用 / 语音 / 关于」分组胶囊导航，支持内嵌系统控制台。

import { lazy, Suspense, type ComponentType } from 'react';
import {
  ArrowLeft,
  BookOpen,
  Boxes,
  FileText,
  Info,
  Palette,
  ShieldCheck,
  User,
  Volume2,
} from 'lucide-react';
import { useQueryClient } from '@tanstack/react-query';
import { matchPath, NavLink, useLocation, useNavigate, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import { useKnowledgeFeatureStatus } from '@/features/knowledge/api';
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
  const knowledgeEnabled = useKnowledgeFeatureStatus().data?.enabled ?? true;
  const state = location.state as { returnTo?: string } | null;
  const returnTo = state?.returnTo ?? '/';
  const selected = params.get('tab');
  const tab: ModelSettingsTab = selected === 'models' || selected === 'roles' ? selected : 'platforms';

  const pathname = location.pathname;
  const isConsoleRoute = pathname === '/console' || pathname.startsWith('/console/');
  const isModelsPage = Boolean(matchPath('/settings/models', pathname));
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
          to: '/settings',
          label: '账号与服务',
          icon: User,
          matchPaths: ['/settings', '/settings/account'],
        },
        {
          key: 'models',
          to: '/settings/models',
          label: '模型控制台',
          icon: Boxes,
          matchPaths: ['/settings/models'],
        },
        ...(knowledgeEnabled
          ? [{
              key: 'knowledge',
              to: '/settings/knowledge',
              label: '知识库管理',
              icon: BookOpen,
              matchPaths: ['/settings/knowledge'],
            }]
          : []),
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
          key: 'appearance',
          to: '/settings/appearance',
          label: '语言与外观',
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
          label: '朗读音色与语音复刻',
          icon: Volume2,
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
          label: '检查更新',
          icon: Info,
          matchPaths: ['/settings/update'],
        },
        {
          key: 'legal',
          to: '/settings/legal',
          label: '隐私政策与服务条款',
          icon: FileText,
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
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-background text-on-background antialiased">
      {/* 顶部上下文导航栏：返回在左上角，设置居中，主题切换在右上角 */}
      <header className="w-full shrink-0 border-b border-outline-variant/60 bg-surface-container-low/60 dark:bg-surface-container-low/60">
        <div className="grid w-full grid-cols-3 items-center px-4 py-3.5 sm:px-6 sm:py-4">
          <div className="flex items-center justify-start">
            <button
              type="button"
              onClick={() => navigate(returnTo, { replace: true })}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3 py-1.5 text-[12px] leading-[16px] font-medium text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
            >
              <ArrowLeft aria-hidden="true" className="size-4" />
              <span>返回</span>
            </button>
          </div>
          <div className="flex items-center justify-center">
            <h1 className="font-headline text-[20px] leading-[26px] font-semibold tracking-[-0.1px] text-on-surface">
              {isConsoleRoute ? '系统控制台' : '设置'}
            </h1>
          </div>
          <div className="flex items-center justify-end">
            <ThemeToggleButton className="border-outline-variant bg-surface-container-lowest hover:bg-surface-container dark:bg-surface-container" />
          </div>
        </div>
      </header>

      <div className="flex min-h-0 flex-1 flex-col overflow-hidden md:flex-row">
        {/* 左侧分组导航（移动端为紧凑横向滑动胶囊栏） */}
        <aside
          aria-label="设置导航"
          className="flex shrink-0 flex-col border-b border-outline-variant bg-surface-container-low px-3 py-2.5 md:w-64 md:overflow-y-auto md:border-r md:border-b-0 md:px-4 md:py-6"
        >
          <nav
            aria-label="设置菜单"
            className="flex flex-nowrap gap-1 overflow-x-auto pb-0.5 [scrollbar-width:none] md:flex-col md:gap-5 md:overflow-visible md:pb-0 [&::-webkit-scrollbar]:hidden"
          >
            {navGroups.map((group) => (
              <div key={group.title} className="flex shrink-0 items-center gap-1 md:flex-col md:items-stretch md:gap-1">
                <div className="hidden px-3 pb-1 text-[11px] leading-[14px] font-medium tracking-[0.3px] text-on-surface-variant md:block">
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
                        'flex shrink-0 items-center gap-2.5 rounded-full border px-3.5 py-2 text-left text-[12px] leading-[16px] font-medium whitespace-nowrap transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30',
                        isActive
                          ? 'border-outline-variant/60 bg-secondary-container text-primary'
                          : 'border-transparent text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
                      )}
                    >
                      <Icon aria-hidden="true" className="size-4 shrink-0" />
                      <span className="truncate">{label}</span>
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
        ) : isModelsPage ? (
          <Suspense fallback={settingsFallback}>
            <ModelSettings tab={tab} onTabChange={setTab} />
          </Suspense>
        ) : isKnowledgePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-5xl px-4 py-5 sm:px-8 sm:py-7">
              {!knowledgeEnabled ? (
                <div className="flex flex-col items-center gap-3 rounded-2xl border border-outline-variant bg-surface-container-lowest px-6 py-12 text-center shadow-subtle dark:bg-surface-container-low">
                  <span className="inline-flex size-11 items-center justify-center rounded-full border border-outline-variant bg-surface-container text-on-surface-variant">
                    <BookOpen aria-hidden="true" className="size-5" />
                  </span>
                  <h2 className="font-headline text-base font-semibold text-on-surface">知识库功能已关闭</h2>
                  <p className="max-w-md text-xs leading-relaxed text-on-surface-variant">
                    管理员已关闭全站知识库功能入口并停止 Milvus 服务，当前无法查看或修改知识库解析配置。
                  </p>
                </div>
              ) : (
                <Suspense fallback={settingsFallback}>
                  <KnowledgeSettings />
                </Suspense>
              )}
            </div>
          </main>
        ) : isAppearancePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-4 py-5 sm:px-8 sm:py-7">
              <AppearanceSettingsPanel />
            </div>
          </main>
        ) : isVoicePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-5xl px-4 py-5 sm:px-8 sm:py-7">
              {user && (
                <Suspense fallback={settingsFallback}>
                  <VoiceSettings
                    key={user.id}
                    accountId={user.id}
                    onOpenModels={() => navigate('/settings/models?tab=models', {
                      replace: true,
                      state: location.state,
                    })}
                  />
                </Suspense>
              )}
            </div>
          </main>
        ) : isUpdatePage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-4 py-5 sm:px-8 sm:py-7">
              <UpdateSettingsPanel />
            </div>
          </main>
        ) : isLegalPage ? (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-4 py-5 sm:px-8 sm:py-7">
              <LegalSettingsPanel />
            </div>
          </main>
        ) : (
          <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-background">
            <div className="mx-auto max-w-4xl px-4 py-5 sm:px-8 sm:py-7">
              <AccountSettingsPanel onLogout={() => void handleLogout()} />
            </div>
          </main>
        )}
      </div>
    </div>
  );
}
