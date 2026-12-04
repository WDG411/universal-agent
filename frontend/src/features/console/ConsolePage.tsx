// 控制台独立于会话侧栏。左侧集中放控制台菜单，右侧渲染当前管理模块。

import { ArrowLeft, Megaphone, Plug, Users } from 'lucide-react';
import { NavLink, useLocation, useMatch, useNavigate } from 'react-router-dom';
import { cn } from '@/shared/lib/cn';
import { AnnouncementManagement } from './AnnouncementManagement';
import { ApiManagement } from './ApiManagement';
import { UserManagement } from './UserManagement';

const sections = [
  { to: '/console', label: '用户管理', icon: Users },
  { to: '/console/apis', label: '接口管理', icon: Plug },
  { to: '/console/announcements', label: '公告管理', icon: Megaphone },
];

export function ConsolePage() {
  const navigate = useNavigate();
  const location = useLocation();
  const isApisPage = Boolean(useMatch('/console/apis'));
  const isAnnouncementsPage = Boolean(useMatch('/console/announcements'));
  const state = location.state as { returnTo?: string } | null;
  const returnTo = state?.returnTo ?? '/';

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-[#F8FAFC] sm:flex-row">
      <aside
        aria-label="控制台侧栏"
        className="flex shrink-0 flex-wrap items-center gap-3 border-b border-[#E2E8F0] bg-[#F8FAFC] px-3 py-2.5 sm:w-60 sm:flex-col sm:flex-nowrap sm:items-stretch sm:gap-4 sm:border-r sm:border-b-0 sm:px-4 sm:py-6"
      >
        <button
          type="button"
          onClick={() => navigate(returnTo, { replace: true })}
          className="inline-flex shrink-0 cursor-pointer items-center gap-2 self-start rounded-lg px-2 py-1.5 text-[13px] font-medium text-[#475569] transition-colors hover:bg-[#F1F5F9] hover:text-[#0F172A] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30"
        >
          <ArrowLeft aria-hidden="true" className="size-4" />
          返回工作台
        </button>

        <nav aria-label="控制台菜单" className="flex flex-wrap gap-1 sm:flex-col">
          {sections.map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              end
              replace
              state={location.state}
              className={({ isActive }) => cn(
                'flex items-center gap-2.5 rounded-lg px-3 py-2 text-[13px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30',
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

      {isApisPage ? (
        <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#F8FAFC]">
          <div className="mx-auto max-w-5xl px-4 py-6 sm:px-6 sm:py-8">
            <ApiManagement />
          </div>
        </main>
      ) : isAnnouncementsPage ? (
        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[#F8FAFC]">
          <div className="mx-auto flex min-h-0 w-full max-w-5xl flex-1 flex-col px-3 py-3 sm:px-6 sm:py-5 lg:px-8">
            <AnnouncementManagement />
          </div>
        </main>
      ) : (
        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[#F8FAFC]">
          <div className="mx-auto flex min-h-0 w-full max-w-5xl flex-1 flex-col px-3 py-3 sm:px-6 sm:py-5 lg:px-8">
            <UserManagement />
          </div>
        </main>
      )}
    </div>
  );
}
