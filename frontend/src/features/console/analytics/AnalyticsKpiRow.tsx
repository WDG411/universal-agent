// 数据大屏第一排：4 张带环比徽章与 Recharts Sparkline 的核心 KPI 卡片（暖羊皮纸/暖炭黑双主题）。

import { Activity, Database, MessageSquare, Zap } from 'lucide-react';
import { Area, AreaChart, Bar, BarChart, ResponsiveContainer } from 'recharts';
import { formatNumber } from '@/shared/lib/format';
import type { AnalyticsOverviewResponse } from '../analyticsApi';
import { DeltaBadge } from './AnalyticsChartParts';
import { formatBytes, formatDuration, type SeriesPoint } from './analyticsFormat';

export interface AnalyticsPeriodStats {
  periodRuns: number;
  periodApi: number;
  periodMailSent: number;
  mailRate: number;
  dauDelta: number | null;
  runsDelta: number | null;
  apiDelta: number | null;
}

interface AnalyticsKpiRowProps {
  data: AnalyticsOverviewResponse;
  series: SeriesPoint[];
  periodStats: AnalyticsPeriodStats;
  successRateNum: number;
  docReadyRate: number;
}

const KPI_CARD_CLASS =
  'flex flex-col justify-between rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle transition-shadow hover:shadow-float dark:bg-surface-container-low';

export function AnalyticsKpiRow({
  data,
  series,
  periodStats,
  successRateNum,
  docReadyRate,
}: AnalyticsKpiRowProps) {
  return (
    <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 xl:grid-cols-4">
      {/* KPI 1: 活跃用户 */}
      <div className={KPI_CARD_CLASS}>
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-on-surface-variant">今日日活 (DAU)</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight tabular-nums text-on-surface">
                {formatNumber(data.realtime.today_dau)}
              </span>
              <DeltaBadge delta={periodStats.dauDelta} />
            </div>
          </div>
          <span className="rounded-xl bg-primary/14 p-2 text-primary">
            <Activity className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <defs>
                <linearGradient id="spark-dau" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="var(--color-primary)" stopOpacity={0.28} />
                  <stop offset="100%" stopColor="var(--color-primary)" stopOpacity={0} />
                </linearGradient>
              </defs>
              <Area
                type="monotone"
                dataKey="active_users"
                stroke="var(--color-primary)"
                strokeWidth={2}
                fill="url(#spark-dau)"
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-outline-variant/60 pt-2 text-[11px] text-on-surface-variant">
          <span>
            5m 在线 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.realtime.online_users_5m)}</strong>
          </span>
          <span>
            累计用户 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.totals.total_users)}</strong>
          </span>
        </div>
      </div>

      {/* KPI 2: 对话执行与响应 */}
      <div className={KPI_CARD_CLASS}>
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-on-surface-variant">近 {data.days} 天对话执行</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight tabular-nums text-on-surface">
                {formatNumber(periodStats.periodRuns)}
              </span>
              <DeltaBadge delta={periodStats.runsDelta} />
            </div>
          </div>
          <span className="rounded-xl bg-success/14 p-2 text-success">
            <MessageSquare className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <defs>
                <linearGradient id="spark-runs" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="var(--color-success)" stopOpacity={0.28} />
                  <stop offset="100%" stopColor="var(--color-success)" stopOpacity={0} />
                </linearGradient>
              </defs>
              <Area
                type="monotone"
                dataKey="chat_runs"
                stroke="var(--color-success)"
                strokeWidth={2}
                fill="url(#spark-runs)"
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-outline-variant/60 pt-2 text-[11px] text-on-surface-variant">
          <span>
            成功率 <strong className="font-mono tabular-nums text-success">{successRateNum}%</strong>
          </span>
          <span>
            平均耗时 <strong className="font-mono tabular-nums text-on-surface">{formatDuration(data.totals.avg_run_duration_ms)}</strong>
          </span>
        </div>
      </div>

      {/* KPI 3: 知识库与向量索引资产 */}
      <div className={KPI_CARD_CLASS}>
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-on-surface-variant">知识库索引文档</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight tabular-nums text-on-surface">
                {formatNumber(data.totals.total_documents)}
              </span>
              <span className="inline-flex items-center rounded-full bg-warning/15 px-2 py-0.5 text-[11px] font-medium text-warning">
                就绪 {docReadyRate}%
              </span>
            </div>
          </div>
          <span className="rounded-xl bg-warning/15 p-2 text-warning">
            <Database className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <BarChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <Bar dataKey="documents_uploaded" fill="var(--color-warning)" radius={[3, 3, 0, 0]} isAnimationActive={false} />
            </BarChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-outline-variant/60 pt-2 text-[11px] text-on-surface-variant">
          <span>
            向量块 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.totals.total_child_chunks)}</strong>
          </span>
          <span>
            存储 <strong className="font-mono tabular-nums text-on-surface">{formatBytes(data.totals.total_storage_bytes)}</strong>
          </span>
        </div>
      </div>

      {/* KPI 4: 系统吞吐与发信健康 */}
      <div className={KPI_CARD_CLASS}>
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-on-surface-variant">近 {data.days} 天 API 吞吐</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight tabular-nums text-on-surface">
                {formatNumber(periodStats.periodApi)}
              </span>
              <DeltaBadge delta={periodStats.apiDelta} />
            </div>
          </div>
          <span className="rounded-xl bg-surface-container p-2 text-primary">
            <Zap className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <defs>
                <linearGradient id="spark-api" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="#C47B3E" stopOpacity={0.28} />
                  <stop offset="100%" stopColor="#C47B3E" stopOpacity={0} />
                </linearGradient>
              </defs>
              <Area
                type="monotone"
                dataKey="api_requests"
                stroke="#C47B3E"
                strokeWidth={2}
                fill="url(#spark-api)"
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-outline-variant/60 pt-2 text-[11px] text-on-surface-variant">
          <span>
            今日 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.realtime.today_api_requests)}</strong>
          </span>
          <span>
            发信送达 <strong className="font-mono tabular-nums text-success">{periodStats.mailRate}%</strong>
          </span>
        </div>
      </div>
    </div>
  );
}
