// 轻量响应式 SVG 环形分布图：展示各状态占比与中心汇总数字。

import { formatNumber } from '@/shared/lib/format';

export interface DonutSegment {
  key: string;
  label: string;
  value: number;
  color: string;
}

export interface StatusDonutChartProps {
  segments: readonly DonutSegment[];
  centerLabel: string;
}

export function StatusDonutChart({ segments, centerLabel }: StatusDonutChartProps) {
  const total = segments.reduce((sum, item) => sum + item.value, 0);
  const radius = 52;
  const circumference = 2 * Math.PI * radius;

  const arcSegments = segments.reduce<
    Array<DonutSegment & { dashLen: number; dashOffset: number }>
  >((acc, seg) => {
    const prevUsed = acc.reduce((s, item) => s + item.dashLen, 0);
    const ratio = total > 0 ? seg.value / total : 0;
    const dashLen = ratio * circumference;
    acc.push({ ...seg, dashLen, dashOffset: -prevUsed });
    return acc;
  }, []);

  return (
    <div className="flex flex-col items-center gap-5 sm:flex-row">
      <div className="relative flex shrink-0 items-center justify-center">
        <svg width="136" height="136" viewBox="0 0 136 136" className="-rotate-90">
          <circle cx="68" cy="68" r={radius} fill="none" stroke="#F1F5F9" strokeWidth="16" />
          {total > 0 &&
            arcSegments.map((seg) =>
              seg.value > 0 ? (
                <circle
                  key={seg.key}
                  cx="68"
                  cy="68"
                  r={radius}
                  fill="none"
                  stroke={seg.color}
                  strokeWidth="16"
                  strokeDasharray={`${seg.dashLen} ${circumference - seg.dashLen}`}
                  strokeDashoffset={seg.dashOffset}
                />
              ) : null,
            )}
        </svg>
        <div className="absolute flex flex-col items-center">
          <span className="text-lg font-bold text-[#0F172A]">{formatNumber(total)}</span>
          <span className="text-[11px] text-[#64748B]">{centerLabel}</span>
        </div>
      </div>

      <div className="w-full flex-1 space-y-2">
        {segments.map((seg) => {
          const pct = total > 0 ? ((seg.value / total) * 100).toFixed(1) : '0.0';
          return (
            <div key={seg.key} className="flex items-center justify-between text-xs">
              <span className="flex items-center gap-2 text-[#475569]">
                <span className="inline-block size-2.5 rounded-full" style={{ backgroundColor: seg.color }} />
                {seg.label}
              </span>
              <span className="font-mono text-[#0F172A]">
                <strong className="font-semibold">{formatNumber(seg.value)}</strong>
                <span className="ml-1.5 text-[#94A3B8]">({pct}%)</span>
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
