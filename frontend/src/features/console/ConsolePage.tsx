import { ArrowLeft, Shield } from 'lucide-react';
import { useLocation, useNavigate } from 'react-router-dom';

export function ConsolePage() {
  const navigate = useNavigate();
  const location = useLocation();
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

        <div className="flex items-center gap-2.5 rounded-lg bg-[#DBEAFE] px-3 py-2 text-[13px] font-medium text-[#1D4ED8]">
          <Shield aria-hidden="true" className="size-4 shrink-0" />
          <span>控制台</span>
        </div>
      </aside>

      <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#F8FAFC]">
        <div className="mx-auto max-w-5xl px-4 py-6 sm:px-6 sm:py-8" />
      </main>
    </div>
  );
}
