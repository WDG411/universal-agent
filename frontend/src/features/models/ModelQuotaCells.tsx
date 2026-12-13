// 模型目录表格的「剩余额度」与「到期时间」纯展示单元格组件（从 CatalogLists.tsx 解耦）。

import type { ModelEntry } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';

function formatQuotaCount(value: number): string {
  if (value >= 1_000_000) {
    const m = value / 1_000_000;
    return `${Number.isInteger(m) ? m : m.toFixed(2).replace(/\.?0+$/, '')}M`;
  }
  if (value >= 1_000) {
    const k = value / 1_000;
    return `${Number.isInteger(k) ? k : k.toFixed(2).replace(/\.?0+$/, '')}K`;
  }
  return String(value);
}

function formatExpiryDate(iso: string): { dateText: string; daysLeft: number } | null {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const day = String(date.getDate()).padStart(2, '0');
  const daysLeft = Math.ceil((date.getTime() - Date.now()) / 86_400_000);
  return { dateText: `${year}/${month}/${day}`, daysLeft };
}

// 参考百炼官方视觉：上方主题色圆角进度条，下方紧贴左对齐无衬线「剩 X / 共 Y」文案；耗尽时显示「免费额度已用尽」。
export function QuotaCell({ model }: { model: ModelEntry }) {
  const exhausted = Boolean(model.quota_exhausted);
  const total = model.quota_total;

  if (exhausted) {
    return (
      <div className="mx-auto flex w-full max-w-[168px] flex-col gap-1.5 text-left">
        <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#FEE2E2]">
          <div className="h-full w-0 rounded-full bg-[#DC2626]" />
        </div>
        <span className="text-xs font-medium text-[#DC2626]">免费额度已用尽</span>
      </div>
    );
  }

  if (total == null || total <= 0) {
    return <span className="text-xs text-[#94A3B8]">—</span>;
  }

  const used = Math.max(0, model.quota_used ?? 0);
  const remaining = model.quota_remaining ?? Math.max(0, total - used);
  if (remaining <= 0) {
    return (
      <div className="mx-auto flex w-full max-w-[168px] flex-col gap-1.5 text-left">
        <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#FEE2E2]" />
        <span className="text-xs font-medium text-[#DC2626]">免费额度已用尽</span>
      </div>
    );
  }

  const pct = Math.max(0, Math.min(100, Math.round((remaining / total) * 100)));
  const barColor = pct <= 10 ? 'bg-[#DC2626]' : pct <= 25 ? 'bg-[#D97706]' : 'bg-[#1D4ED8]';

  return (
    <div className="mx-auto flex w-full max-w-[168px] flex-col gap-1.5 text-left">
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
        <div className={cn('h-full rounded-full transition-all', barColor)} style={{ width: `${pct}%` }} />
      </div>
      <div className="text-xs leading-none tabular-nums text-[#475569]">
        <span className="font-medium text-[#0F172A]">剩 {formatQuotaCount(remaining)}</span>
        <span className="mx-1 text-[#94A3B8]">/</span>
        <span>共 {formatQuotaCount(total)}</span>
      </div>
    </div>
  );
}

export function ExpiryCell({ model }: { model: ModelEntry }) {
  if (model.quota_reset_policy === 'monthly') {
    return <span className="text-xs font-medium text-[#0F766E]">每月刷新</span>;
  }
  if (!model.quota_expires_at) {
    return <span className="text-xs text-[#94A3B8]">—</span>;
  }
  const parsed = formatExpiryDate(model.quota_expires_at);
  if (!parsed) {
    return <span className="text-xs text-[#94A3B8]">—</span>;
  }
  return (
    <div className="flex flex-col items-center gap-0.5 text-xs tabular-nums">
      <span className="text-[#0F172A]">{parsed.dateText}</span>
      {parsed.daysLeft <= 0 ? (
        <span className="text-[11px] font-medium text-[#DC2626]">已过期</span>
      ) : (
        <span className={cn('text-[11px]', parsed.daysLeft <= 7 ? 'font-medium text-[#D97706]' : 'text-[#64748B]')}>
          剩余 {parsed.daysLeft} 天
        </span>
      )}
    </div>
  );
}
