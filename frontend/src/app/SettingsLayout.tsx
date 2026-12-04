// 设置独立于会话侧栏。左侧集中放设置菜单，右侧渲染当前设置页面。

import { ArrowLeft, Boxes, Database, Mic } from 'lucide-react';
import { Navigate, NavLink, useLocation, useMatch, useNavigate, useSearchParams } from 'react-router-dom';
import { useAuthStore } from '@/features/auth/store';
import { VoiceSettings } from '@/features/conversations/voice/VoiceSettings';
import { KnowledgeSettings } from '@/features/knowledge/KnowledgeSettings';
import { ModelSettings, type ModelSettingsTab } from '@/features/models/ModelSettings';
import { cn } from '@/shared/lib/cn';

const sections = [
  { to: '/settings', label: '模型控制台', icon: Boxes },
  { to: '/settings/knowledge', label: '知识库', icon: Database },
  { to: '/settings/voice', label: '语音', icon: Mic },
];

export function SettingsLayout() {
  const navigate = useNavigate();
  const location = useLocation();
  const [params, setParams] = useSearchParams();
  const isVoicePage = Boolean(useMatch('/settings/voice'));
  const isKnowledgePage = Boolean(useMatch('/settings/knowledge'));
  const user = useAuthStore((state) => state.user);
  const state = location.state as { returnTo?: string } | null;
  // 从工作台打开时恢复原路径，直接打开设置则回首页。
  const returnTo = state?.returnTo ?? '/';
  const selected = params.get('tab');
  const tab = selected === 'models' || selected === 'roles' ? selected : 'platforms';

  function setTab(nextTab: ModelSettingsTab) {
    const nextParams = new URLSearchParams(params);
    if (nextTab === 'platforms') nextParams.delete('tab');
    else nextParams.set('tab', nextTab);
    setParams(nextParams, { replace: true, state: location.state, preventScrollReset: true });
  }

  if (!isVoicePage && selected === 'voice') {
    return <Navigate to="/settings/voice" replace state={location.state} />;
  }
  if (!isKnowledgePage && selected === 'knowledge') {
    return <Navigate to="/settings/knowledge" replace state={location.state} />;
  }

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-[#f8fafc] sm:flex-row">
      <aside
        aria-label="设置侧栏"
        className="flex shrink-0 flex-wrap items-center gap-3 border-b border-slate-200/85 bg-slate-50/90 px-3 py-2.5 sm:w-60 sm:flex-col sm:flex-nowrap sm:items-stretch sm:gap-4 sm:border-r sm:border-b-0 sm:px-4 sm:py-6"
      >
        <button
          type="button"
          onClick={() => navigate(returnTo, { replace: true })}
          className="flex shrink-0 cursor-pointer items-center gap-2 rounded-xl px-2.5 py-2 text-sm font-medium text-slate-600 transition-colors hover:bg-slate-200/60 hover:text-slate-950 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/35"
        >
          <ArrowLeft aria-hidden="true" className="h-4 w-4" />
          返回工作台
        </button>
        <div className="hidden px-2.5 pt-1 text-lg font-semibold tracking-tight text-slate-900 sm:block">工作台设置</div>
        <nav aria-label="设置菜单" className="flex flex-wrap gap-1.5 sm:flex-col">
          {sections.map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              end
              replace
              state={location.state}
              className={({ isActive }) => cn(
                'flex items-center gap-2.5 rounded-xl px-3 py-2 text-sm font-medium transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/40',
                isActive
                  ? 'bg-blue-50 text-blue-700 ring-1 ring-blue-200/80 hover:bg-blue-100/70'
                  : 'text-slate-600 hover:bg-slate-200/60 hover:text-slate-950',
              )}
            >
              <Icon aria-hidden="true" className="size-4 shrink-0" />
              {label}
            </NavLink>
          ))}
        </nav>
      </aside>
      {isKnowledgePage ? (
        <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#f8fafc]">
          <div className="mx-auto max-w-5xl px-5 py-8 sm:px-10 sm:py-10">
            <header className="mb-6 flex items-center gap-3.5">
              <div className="grid size-10 shrink-0 place-items-center rounded-xl border border-blue-200/80 bg-blue-50/80 text-blue-600">
                <Database aria-hidden="true" className="size-5" />
              </div>
              <h1 className="text-xl font-semibold tracking-tight text-slate-950">知识库</h1>
            </header>
            <KnowledgeSettings />
          </div>
        </main>
      ) : isVoicePage ? (
        <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#f8fafc]">
          <div className="mx-auto max-w-5xl px-5 py-8 sm:px-10 sm:py-10">
            <header className="mb-6 flex items-center gap-3.5">
              <div className="grid size-10 shrink-0 place-items-center rounded-xl border border-blue-200/80 bg-blue-50/80 text-blue-600">
                <Mic aria-hidden="true" className="size-5" />
              </div>
              <h1 className="text-xl font-semibold tracking-tight text-slate-950">语音</h1>
            </header>
            {user && (
              <VoiceSettings key={user.id} accountId={user.id} onOpenModels={() => navigate('/settings?tab=models', {
                replace: true, state: location.state,
              })} />
            )}
          </div>
        </main>
      ) : (
        <ModelSettings tab={tab} onTabChange={setTab} />
      )}
    </div>
  );
}
