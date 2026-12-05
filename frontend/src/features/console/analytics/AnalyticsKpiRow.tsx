// 数据大屏第一排：4 张带环比徽章与 Recharts Sparkline 的核心 KPI 卡片。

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
      <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs transition-shadow hover:shadow-sm">
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-[#64748B]">今日日活 (DAU)</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight text-[#0F172A]">
                {formatNumber(data.realtime.today_dau)}
              </span>
              <DeltaBadge delta={periodStats.dauDelta} />
            </div>
          </div>
          <span className="rounded-xl bg-blue-50 p-2 text-blue-600">
            <Activity className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <defs>
                <linearGradient id="spark-dau" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="#2563EB" stopOpacity={0.25} />
                  <stop offset="100%" stopColor="#2563EB" stopOpacity={0} />
                </linearGradient>
              </defs>
              <Area
                type="monotone"
                dataKey="active_users"
                stroke="#2563EB"
                strokeWidth={2}
                fill="url(#spark-dau)"
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-slate-100 pt-2 text-[11px] text-[#64748B]">
          <span>
            5m 在线 <strong className="font-mono text-[#0F172A]">{formatNumber(data.realtime.online_users_5m)}</strong>
          </span>
          <span>
            累计用户 <strong className="font-mono text-[#0F172A]">{formatNumber(data.totals.total_users)}</strong>
          </span>
        </div>
      </div>

      {/* KPI 2: 对话执行与响应 */}
      <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs transition-shadow hover:shadow-sm">
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-[#64748B]">近 {data.days} 天对话执行</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight text-[#0F172A]">
                {formatNumber(periodStats.periodRuns)}
              </span>
              <DeltaBadge delta={periodStats.runsDelta} />
            </div>
          </div>
          <span className="rounded-xl bg-emerald-50 p-2 text-emerald-600">
            <MessageSquare className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <defs>
                <linearGradient id="spark-runs" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="#10B981" stopOpacity={0.25} />
                  <stop offset="100%" stopColor="#10B981" stopOpacity={0} />
                </linearGradient>
              </defs>
              <Area
                type="monotone"
                dataKey="chat_runs"
                stroke="#10B981"
                strokeWidth={2}
                fill="url(#spark-runs)"
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-slate-100 pt-2 text-[11px] text-[#64748B]">
          <span>
            成功率 <strong className="font-mono text-emerald-600">{successRateNum}%</strong>
          </span>
          <span>
            平均耗时 <strong className="font-mono text-[#0F172A]">{formatDuration(data.totals.avg_run_duration_ms)}</strong>
          </span>
        </div>
      </div>

      {/* KPI 3: 知识库与向量索引资产 */}
      <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs transition-shadow hover:shadow-sm">
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-[#64748B]">知识库索引文档</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight text-[#0F172A]">
                {formatNumber(data.totals.total_documents)}
              </span>
              <span className="inline-flex items-center rounded-full bg-amber-50 px-2 py-0.5 text-[11px] font-medium text-amber-700">
                就绪 {docReadyRate}%
              </span>
            </div>
          </div>
          <span className="rounded-xl bg-amber-50 p-2 text-amber-600">
            <Database className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <BarChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <Bar dataKey="documents_uploaded" fill="#F59E0B" radius={[3, 3, 0, 0]} isAnimationActive={false} />
            </BarChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-slate-100 pt-2 text-[11px] text-[#64748B]">
          <span>
            向量块 <strong className="font-mono text-[#0F172A]">{formatNumber(data.totals.total_child_chunks)}</strong>
          </span>
          <span>
            存储 <strong className="font-mono text-[#0F172A]">{formatBytes(data.totals.total_storage_bytes)}</strong>
          </span>
        </div>
      </div>

      {/* KPI 4: 系统吞吐与发信健康 */}
      <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs transition-shadow hover:shadow-sm">
        <div className="flex items-start justify-between gap-2">
          <div>
            <span className="text-xs font-medium text-[#64748B]">近 {data.days} 天 API 吞吐</span>
            <div className="mt-1.5 flex items-baseline gap-2">
              <span className="font-mono text-2xl font-bold tracking-tight text-[#0F172A]">
                {formatNumber(periodStats.periodApi)}
              </span>
              <DeltaBadge delta={periodStats.apiDelta} />
            </div>
          </div>
          <span className="rounded-xl bg-sky-50 p-2 text-sky-600">
            <Zap className="size-4" />
          </span>
        </div>
        <div className="mt-2 h-11 w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={series} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
              <defs>
                <linearGradient id="spark-api" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="#0EA5E9" stopOpacity={0.25} />
                  <stop offset="100%" stopColor="#0EA5E9" stopOpacity={0} />
                </linearGradient>
              </defs>
              <Area
                type="monotone"
                dataKey="api_requests"
                stroke="#0EA5E9"
                strokeWidth={2}
                fill="url(#spark-api)"
                isAnimationActive={false}
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
        <div className="mt-2 flex items-center justify-between border-t border-slate-100 pt-2 text-[11px] text-[#64748B]">
          <span>
            今日 <strong className="font-mono text-[#0F172A]">{formatNumber(data.realtime.today_api_requests)}</strong>
          </span>
          <span>
            发信送达 <strong className="font-mono text-emerald-600">{periodStats.mailRate}%</strong>
          </span>
        </div>
      </div>
    </div>
  );
}
