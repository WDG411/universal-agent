// 轻量响应式 SVG 面积折线趋势图：支持多系列叠加、悬停准星与浮动详情卡片。

import { useMemo, useState } from 'react';
import { formatNumber, formatShortDate } from '@/shared/lib/format';

export interface TrendSeriesConfig<TPoint> {
  key: keyof TPoint;
  label: string;
  color: string;
  fill: string;
}

export interface TrendAreaChartProps<TPoint extends { date: string }> {
  data: TPoint[];
  series: readonly TrendSeriesConfig<TPoint>[];
}

export function TrendAreaChart<TPoint extends { date: string }>({
  data,
  series,
}: TrendAreaChartProps<TPoint>) {
  const [hoveredIdx, setHoveredIdx] = useState<number | null>(null);

  const width = 760;
  const height = 240;
  const pad = { top: 18, right: 18, bottom: 30, left: 42 };
  const plotW = width - pad.left - pad.right;
  const plotH = height - pad.top - pad.bottom;

  const maxValue = useMemo(() => {
    let maxVal = 0;
    for (const point of data) {
      for (const s of series) {
        const v = Number(point[s.key] ?? 0);
        if (v > maxVal) maxVal = v;
      }
    }
    return Math.max(4, Math.ceil(maxVal * 1.15));
  }, [data, series]);

  const xFor = (idx: number) => {
    if (data.length <= 1) return pad.left + plotW / 2;
    return pad.left + (idx / (data.length - 1)) * plotW;
  };

  const yFor = (val: number) => pad.top + plotH - (val / maxValue) * plotH;

  const yTicks = [0, 0.25, 0.5, 0.75, 1].map((ratio) => Math.round(maxValue * ratio));
  const xLabelStep = data.length > 16 ? 4 : data.length > 10 ? 2 : 1;
  const activePoint = hoveredIdx !== null ? data[hoveredIdx] : null;

  return (
    <div className="relative w-full">
      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="h-56 w-full select-none sm:h-64"
        onMouseLeave={() => setHoveredIdx(null)}
      >
        {yTicks.map((tick, idx) => {
          const y = yFor(tick);
          return (
            <g key={idx}>
              <line
                x1={pad.left}
                x2={width - pad.right}
                y1={y}
                y2={y}
                stroke="#E2E8F0"
                strokeDasharray={idx === 0 ? undefined : '3 3'}
                strokeWidth={1}
              />
              <text
                x={pad.left - 8}
                y={y + 4}
                textAnchor="end"
                className="fill-[#64748B] text-[10px]"
              >
                {tick}
              </text>
            </g>
          );
        })}

        {series.map((s) => {
          if (data.length === 0) return null;
          const coords = data.map((p, i) => ({
            x: xFor(i),
            y: yFor(Number(p[s.key] ?? 0)),
          }));
          const linePath = coords.map((c, i) => `${i === 0 ? 'M' : 'L'}${c.x},${c.y}`).join(' ');
          const areaPath = `${linePath} L${coords[coords.length - 1].x},${pad.top + plotH} L${coords[0].x},${pad.top + plotH} Z`;
          return (
            <g key={String(s.key)}>
              <path d={areaPath} fill={s.fill} />
              <path d={linePath} fill="none" stroke={s.color} strokeWidth={2.2} strokeLinejoin="round" />
            </g>
          );
        })}

        {hoveredIdx !== null && data[hoveredIdx] && (
          <g>
            <line
              x1={xFor(hoveredIdx)}
              x2={xFor(hoveredIdx)}
              y1={pad.top}
              y2={pad.top + plotH}
              stroke="#94A3B8"
              strokeDasharray="3 3"
              strokeWidth={1}
            />
            {series.map((s) => (
              <circle
                key={String(s.key)}
                cx={xFor(hoveredIdx)}
                cy={yFor(Number(data[hoveredIdx][s.key] ?? 0))}
                r={4}
                fill="#FFFFFF"
                stroke={s.color}
                strokeWidth={2.5}
              />
            ))}
          </g>
        )}

        {data.map((point, idx) => {
          if (idx % xLabelStep !== 0 && idx !== data.length - 1) return null;
          return (
            <text
              key={point.date}
              x={xFor(idx)}
              y={height - 8}
              textAnchor="middle"
              className="fill-[#64748B] text-[10px]"
            >
              {formatShortDate(point.date)}
            </text>
          );
        })}

        {data.map((point, idx) => {
          const stepW = data.length > 1 ? plotW / (data.length - 1) : plotW;
          const x = Math.max(pad.left, xFor(idx) - stepW / 2);
          return (
            <rect
              key={point.date}
              x={x}
              y={pad.top}
              width={stepW}
              height={plotH}
              fill="transparent"
              onMouseEnter={() => setHoveredIdx(idx)}
            />
          );
        })}
      </svg>

      {activePoint && hoveredIdx !== null && (
        <div
          className="pointer-events-none absolute top-2 z-10 rounded-lg border border-[#E2E8F0] bg-white/95 px-3 py-2 text-xs shadow-md backdrop-blur-sm"
          style={{
            left: hoveredIdx > data.length * 0.65 ? undefined : '52px',
            right: hoveredIdx > data.length * 0.65 ? '20px' : undefined,
          }}
        >
          <p className="mb-1 font-semibold text-[#0F172A]">{activePoint.date}</p>
          <div className="space-y-0.5">
            {series.map((s) => (
              <div key={String(s.key)} className="flex items-center justify-between gap-4">
                <span className="flex items-center gap-1.5 text-[#475569]">
                  <span className="inline-block size-2 rounded-full" style={{ backgroundColor: s.color }} />
                  {s.label}
                </span>
                <span className="font-mono font-semibold text-[#0F172A]">
                  {formatNumber(Number(activePoint[s.key] ?? 0))}
                </span>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
