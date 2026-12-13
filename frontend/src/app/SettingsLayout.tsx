// 设置独立于会话侧栏。桌面端左侧导航、移动端顶部横向滑动菜单，三个子页按需懒加载。

import { lazy, Suspense } from 'react';
import { ArrowLeft, Boxes, Database, Mic } from 'lucide-react';
import { NavLink, useLocation, useMatch, useNavigate, useSearchParams } from 'react-router-dom';
import { useAuthStore } from '@/features/auth/store';
import type { ModelSettingsTab } from '@/features/models/ModelSettings';
import { cn } from '@/shared/lib/cn';

const ModelSettings = lazy(() =>
  import('@/features/models/ModelSettings').then((m) => ({ default: m.ModelSettings })),
);
const KnowledgeSettings = lazy(() =>
  import('@/features/knowledge/KnowledgeSettings').then((m) => ({ default: m.KnowledgeSettings })),
);
const VoiceSettings = lazy(() =>
  import('@/features/conversations/voice/VoiceSettings').then((m) => ({ default: m.VoiceSettings })),
);

const sections = [
  { to: '/settings', label: '模型控制台', icon: Boxes },
  { to: '/settings/knowledge', label: '知识库', icon: Database },
  { to: '/settings/voice', label: '语音', icon: Mic },
];

const settingsFallback = (
  <div className="flex flex-1 items-center justify-center py-12 text-xs text-[#64748B]">
    正在加载设置页面…
  </div>
);

export function SettingsLayout() {
  const navigate = useNavigate();
  const location = useLocation();
  const [params, setParams] = useSearchParams();
  const isVoicePage = Boolean(useMatch('/settings/voice'));
  const isKnowledgePage = Boolean(useMatch('/settings/knowledge'));
  const user = useAuthStore((state) => state.user);
  const state = location.state as { returnTo?: string } | null;
  const returnTo = state?.returnTo ?? '/';
  const selected = params.get('tab');
  const tab = selected === 'models' || selected === 'roles' ? selected : 'platforms';

  function setTab(nextTab: ModelSettingsTab) {
    const nextParams = new URLSearchParams(params);
    if (nextTab === 'platforms') nextParams.delete('tab');
    else nextParams.set('tab', nextTab);
    setParams(nextParams, { replace: true, state: location.state, preventScrollReset: true });
  }

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-[#F8FAFC] sm:flex-row">
      <aside
        aria-label="设置侧栏"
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
          <span className="text-xs font-semibold text-[#64748B] sm:hidden">偏好设置</span>
        </div>

        <nav
          aria-label="设置菜单"
          className="flex flex-nowrap gap-1 overflow-x-auto pb-0.5 [scrollbar-width:none] sm:flex-col sm:overflow-visible sm:pb-0 [&::-webkit-scrollbar]:hidden"
        >
          {sections.map(({ to, label, icon: Icon }) => (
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

      {isKnowledgePage ? (
        <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#F8FAFC]">
          <div className="mx-auto max-w-5xl px-3 py-4 sm:px-6 sm:py-8">
            <Suspense fallback={settingsFallback}>
              <KnowledgeSettings />
            </Suspense>
          </div>
        </main>
      ) : isVoicePage ? (
        <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#F8FAFC]">
          <div className="mx-auto max-w-5xl px-3 py-4 sm:px-6 sm:py-8">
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
      ) : (
        <Suspense fallback={settingsFallback}>
          <ModelSettings tab={tab} onTabChange={setTab} />
        </Suspense>
      )}
    </div>
  );
}
