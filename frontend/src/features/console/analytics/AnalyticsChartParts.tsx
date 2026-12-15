// 数据大屏共享 UI 子组件：暖色环比徽章与 Recharts 反色浮层 Tooltip。

import { TrendingDown, TrendingUp } from 'lucide-react';
import { cn } from '@/shared/lib/cn';
import { formatNumber } from '@/shared/lib/format';

export function DeltaBadge({ delta, suffix = '较昨日' }: { delta: number | null; suffix?: string }) {
  if (delta === null) {
    return (
      <span className="inline-flex items-center gap-0.5 rounded-full bg-primary/14 px-2 py-0.5 text-[11px] font-medium text-primary">
        新增
      </span>
    );
  }
  if (delta === 0) {
    return (
      <span className="inline-flex items-center rounded-full bg-surface-container px-2 py-0.5 text-[11px] font-medium text-on-surface-variant">
        持平
      </span>
    );
  }
  const positive = delta > 0;
  return (
    <span
      className={cn(
        'inline-flex items-center gap-0.5 rounded-full px-2 py-0.5 font-mono text-[11px] font-medium tabular-nums',
        positive ? 'bg-success/14 text-success' : 'bg-error-container text-on-error-container',
      )}
      title={suffix}
    >
      {positive ? <TrendingUp className="size-3" /> : <TrendingDown className="size-3" />}
      {positive ? `+${delta}%` : `${delta}%`}
    </span>
  );
}

interface TooltipPayloadEntry {
  name?: string;
  value?: number;
  color?: string;
}

export function DarkTooltip({
  active,
  label,
  payload,
}: {
  active?: boolean;
  label?: string;
  payload?: TooltipPayloadEntry[];
}) {
  if (!active || !payload?.length) return null;
  return (
    <div className="rounded-xl border border-outline-variant bg-inverse-surface/95 px-3.5 py-2.5 text-xs text-inverse-on-surface shadow-float backdrop-blur-sm">
      {label && <p className="mb-1.5 font-mono text-[11px] font-medium opacity-75">{label}</p>}
      <div className="space-y-1">
        {payload.map((entry, idx) => (
          <div key={`${entry.name ?? idx}`} className="flex items-center justify-between gap-5">
            <span className="flex items-center gap-1.5 opacity-90">
              <span
                className="inline-block size-2 rounded-full"
                style={{ backgroundColor: entry.color || 'var(--color-inverse-primary)' }}
              />
              {entry.name}
            </span>
            <span className="font-mono font-semibold tabular-nums">
              {formatNumber(Number(entry.value ?? 0))}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
