// 数据大屏概览图表区：主交互趋势图、对话执行状态分布、RAG 入库流水线、模型资产分布与活跃用户 Top 5。

import { useMemo, useState } from 'react';
import { Cpu, Database, Flame } from 'lucide-react';
import {
  Area,
  Bar,
  BarChart,
  CartesianGrid,
  Cell,
  ComposedChart,
  Line,
  Pie,
  PieChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts';
import { cn } from '@/shared/lib/cn';
import { formatNumber } from '@/shared/lib/format';
import type { AnalyticsOverviewResponse } from '../analyticsApi';
import { DarkTooltip } from './AnalyticsChartParts';
import {
  formatBytes,
  MODEL_KIND_META,
  PROVIDER_LABELS,
  type SeriesPoint,
} from './analyticsFormat';

type ChartMetricTab = 'runs' | 'users' | 'throughput';

const METRIC_TABS: readonly { key: ChartMetricTab; label: string }[] = [
  { key: 'runs', label: '对话执行与完成' },
  { key: 'users', label: '用户活跃与增长' },
  { key: 'throughput', label: 'API 吞吐与文档' },
];

interface AnalyticsOverviewChartsProps {
  data: AnalyticsOverviewResponse;
  series: SeriesPoint[];
  successRateNum: number;
}

export function AnalyticsOverviewCharts({
  data,
  series,
  successRateNum,
}: AnalyticsOverviewChartsProps) {
  const [metricTab, setMetricTab] = useState<ChartMetricTab>('runs');

  const runPieData = useMemo(() => {
    const b = data.run_status_breakdown;
    return [
      { key: 'completed', name: '成功完成', value: b.completed, color: '#10B981' },
      { key: 'interrupted', name: '人工中断', value: b.interrupted, color: '#F59E0B' },
      { key: 'cancelled', name: '用户取消', value: b.cancelled, color: '#94A3B8' },
      { key: 'error', name: '异常失败', value: b.error, color: '#EF4444' },
      { key: 'running', name: '执行中', value: b.running, color: '#2563EB' },
    ];
  }, [data]);

  const docPipelineData = useMemo(() => {
    const d = data.document_status_breakdown;
    return [
      { name: '已就绪', count: d.ready, color: '#10B981' },
      { name: '入库中', count: d.processing, color: '#2563EB' },
      { name: '待入库', count: d.uploaded, color: '#F59E0B' },
      { name: '解析失败', count: d.failed, color: '#EF4444' },
    ];
  }, [data]);

  const modelBarData = useMemo(() => {
    const map = new Map(data.model_kind_distribution.map((item) => [item.key, item.count]));
    return Object.entries(MODEL_KIND_META).map(([key, meta]) => ({
      key,
      name: meta.label,
      count: map.get(key) ?? 0,
      color: meta.color,
    }));
  }, [data]);

  const topUserMaxRuns = useMemo(
    () => Math.max(1, ...data.top_active_users.map((u) => u.run_count)),
    [data],
  );

  return (
    <>
      {/* 第二排：主交互式趋势图（8 列）+ 对话执行状态环形图（4 列） */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
        <div className="rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-8">
          <div className="mb-4 flex flex-col gap-2.5 sm:flex-row sm:items-center sm:justify-between">
            <div className="inline-flex flex-wrap gap-1 rounded-xl bg-[#F1F5F9] p-1">
              {METRIC_TABS.map((tab) => (
                <button
                  key={tab.key}
                  type="button"
                  onClick={() => setMetricTab(tab.key)}
                  className={cn(
                    'cursor-pointer rounded-lg px-3 py-1.5 text-xs font-medium transition-all',
                    metricTab === tab.key
                      ? 'bg-white text-[#0F172A] shadow-2xs'
                      : 'text-[#64748B] hover:text-[#0F172A]',
                  )}
                >
                  {tab.label}
                </button>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-3.5 text-xs text-[#475569]">
              {metricTab === 'runs' && (
                <>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#2563EB]" />对话总量
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#10B981]" />成功完成
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#EF4444]" />异常失败
                  </span>
                </>
              )}
              {metricTab === 'users' && (
                <>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#2563EB]" />日活 DAU
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#8B5CF6]" />新增注册
                  </span>
                </>
              )}
              {metricTab === 'throughput' && (
                <>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#0EA5E9]" />API 请求
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#F59E0B]" />文档上传
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#10B981]" />邮件发信
                  </span>
                </>
              )}
            </div>
          </div>

          <div className="h-72 w-full">
            <ResponsiveContainer width="100%" height="100%">
              {metricTab === 'runs' ? (
                <ComposedChart data={series} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
                  <defs>
                    <linearGradient id="area-runs" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="#2563EB" stopOpacity={0.2} />
                      <stop offset="100%" stopColor="#2563EB" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="#F1F5F9" vertical={false} />
                  <XAxis dataKey="shortDate" tick={{ fontSize: 11, fill: '#64748B' }} axisLine={false} tickLine={false} />
                  <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: '#94A3B8' }} axisLine={false} tickLine={false} />
                  <Tooltip content={<DarkTooltip />} />
                  <Area type="monotone" dataKey="chat_runs" name="对话总量" stroke="#2563EB" strokeWidth={2.2} fill="url(#area-runs)" />
                  <Line type="monotone" dataKey="chat_runs_completed" name="成功完成" stroke="#10B981" strokeWidth={2} dot={false} />
                  <Bar dataKey="chat_runs_failed" name="异常失败" fill="#EF4444" barSize={10} radius={[4, 4, 0, 0]} />
                </ComposedChart>
              ) : metricTab === 'users' ? (
                <ComposedChart data={series} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
                  <defs>
                    <linearGradient id="area-users" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="#2563EB" stopOpacity={0.22} />
                      <stop offset="100%" stopColor="#2563EB" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="#F1F5F9" vertical={false} />
                  <XAxis dataKey="shortDate" tick={{ fontSize: 11, fill: '#64748B' }} axisLine={false} tickLine={false} />
                  <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: '#94A3B8' }} axisLine={false} tickLine={false} />
                  <Tooltip content={<DarkTooltip />} />
                  <Area type="monotone" dataKey="active_users" name="日活 DAU" stroke="#2563EB" strokeWidth={2.2} fill="url(#area-users)" />
                  <Bar dataKey="new_users" name="新增注册" fill="#8B5CF6" barSize={14} radius={[4, 4, 0, 0]} />
                </ComposedChart>
              ) : (
                <ComposedChart data={series} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
                  <defs>
                    <linearGradient id="area-throughput" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="#0EA5E9" stopOpacity={0.22} />
                      <stop offset="100%" stopColor="#0EA5E9" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="#F1F5F9" vertical={false} />
                  <XAxis dataKey="shortDate" tick={{ fontSize: 11, fill: '#64748B' }} axisLine={false} tickLine={false} />
                  <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: '#94A3B8' }} axisLine={false} tickLine={false} />
                  <Tooltip content={<DarkTooltip />} />
                  <Area type="monotone" dataKey="api_requests" name="API 请求" stroke="#0EA5E9" strokeWidth={2.2} fill="url(#area-throughput)" />
                  <Bar dataKey="documents_uploaded" name="文档上传" fill="#F59E0B" barSize={10} radius={[4, 4, 0, 0]} />
                  <Line type="monotone" dataKey="mail_sent" name="邮件发信" stroke="#10B981" strokeWidth={2} dot={false} />
                </ComposedChart>
              )}
            </ResponsiveContainer>
          </div>
        </div>

        {/* 对话执行健康分布（Recharts Donut） */}
        <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-4">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold text-[#0F172A]">对话执行状态分布</h2>
            <span className="font-mono text-xs text-[#64748B]">
              总计 {formatNumber(data.totals.total_runs)}
            </span>
          </div>

          <div className="relative mx-auto my-2 h-48 w-full max-w-[220px]">
            <ResponsiveContainer width="100%" height="100%">
              <PieChart>
                <Pie
                  data={
                    data.totals.total_runs > 0
                      ? runPieData.filter((d) => d.value > 0)
                      : [{ name: '暂无数据', value: 1, color: '#E2E8F0' }]
                  }
                  dataKey="value"
                  nameKey="name"
                  cx="50%"
                  cy="50%"
                  innerRadius={60}
                  outerRadius={82}
                  paddingAngle={data.totals.total_runs > 0 ? 3 : 0}
                  cornerRadius={5}
                  stroke="none"
                >
                  {(data.totals.total_runs > 0
                    ? runPieData.filter((d) => d.value > 0)
                    : [{ name: '暂无数据', value: 1, color: '#E2E8F0' }]
                  ).map((entry) => (
                    <Cell key={entry.name} fill={entry.color} />
                  ))}
                </Pie>
                {data.totals.total_runs > 0 && <Tooltip content={<DarkTooltip />} />}
              </PieChart>
            </ResponsiveContainer>
            <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
              <span className="font-mono text-2xl font-bold text-[#0F172A]">{successRateNum}%</span>
              <span className="text-[11px] text-[#64748B]">执行成功率</span>
            </div>
          </div>

          <div className="space-y-2">
            {runPieData.map((seg) => {
              const pct = data.totals.total_runs > 0 ? Math.round((seg.value / data.totals.total_runs) * 100) : 0;
              return (
                <div key={seg.key} className="flex items-center justify-between text-xs">
                  <span className="flex items-center gap-2 text-[#475569]">
                    <span className="size-2 rounded-full" style={{ backgroundColor: seg.color }} />
                    {seg.name}
                  </span>
                  <span className="font-mono text-[#0F172A]">
                    {formatNumber(seg.value)}{' '}
                    <span className="text-[11px] text-[#94A3B8]">({pct}%)</span>
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </div>

      {/* 第三排：AI 业务深度洞察（3 等分：RAG 入库流水线 + 模型资产分布 + 活跃用户 Top 5） */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
        {/* 知识库文档与入库流水线 */}
        <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-4">
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Database className="size-4 text-amber-500" />
              <h2 className="text-sm font-semibold text-[#0F172A]">RAG 知识库入库状态</h2>
            </div>
            <span className="text-xs text-[#64748B]">{formatNumber(data.totals.total_knowledge_bases)} 个库</span>
          </div>

          <div className="h-44 w-full">
            <ResponsiveContainer width="100%" height="100%">
              <BarChart data={docPipelineData} layout="vertical" margin={{ top: 4, right: 16, left: 4, bottom: 4 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="#F1F5F9" horizontal={false} />
                <XAxis type="number" allowDecimals={false} tick={{ fontSize: 11, fill: '#94A3B8' }} axisLine={false} tickLine={false} />
                <YAxis type="category" dataKey="name" width={60} tick={{ fontSize: 11, fill: '#475569' }} axisLine={false} tickLine={false} />
                <Tooltip content={<DarkTooltip />} />
                <Bar dataKey="count" name="文档数" radius={[0, 6, 6, 0]} barSize={18}>
                  {docPipelineData.map((entry) => (
                    <Cell key={entry.name} fill={entry.color} />
                  ))}
                </Bar>
              </BarChart>
            </ResponsiveContainer>
          </div>

          <div className="mt-3 grid grid-cols-3 gap-2 border-t border-slate-100 pt-3 text-center">
            <div className="rounded-lg bg-[#F8FAFC] py-1.5">
              <p className="text-[10px] text-[#64748B]">父章节块</p>
              <p className="font-mono text-xs font-semibold text-[#0F172A]">
                {formatNumber(data.totals.total_parent_chunks)}
              </p>
            </div>
            <div className="rounded-lg bg-[#F8FAFC] py-1.5">
              <p className="text-[10px] text-[#64748B]">子向量块</p>
              <p className="font-mono text-xs font-semibold text-[#0F172A]">
                {formatNumber(data.totals.total_child_chunks)}
              </p>
            </div>
            <div className="rounded-lg bg-[#F8FAFC] py-1.5">
              <p className="text-[10px] text-[#64748B]">文档体积</p>
              <p className="font-mono text-xs font-semibold text-[#0F172A]">
                {formatBytes(data.totals.total_storage_bytes)}
              </p>
            </div>
          </div>
        </div>

        {/* 模型资产与平台分布 */}
        <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-4">
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Cpu className="size-4 text-blue-600" />
              <h2 className="text-sm font-semibold text-[#0F172A]">模型资产分布</h2>
            </div>
            <span className="text-xs text-[#64748B]">
              {formatNumber(data.totals.total_models)} 模型 · {formatNumber(data.totals.total_platforms)} 平台
            </span>
          </div>

          <div className="h-44 w-full">
            <ResponsiveContainer width="100%" height="100%">
              <BarChart data={modelBarData} margin={{ top: 8, right: 8, left: -20, bottom: 0 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="#F1F5F9" vertical={false} />
                <XAxis
                  dataKey="name"
                  tick={{ fontSize: 10, fill: '#64748B' }}
                  axisLine={false}
                  tickLine={false}
                  interval={0}
                  tickFormatter={(v: string) => v.split(' ')[0]}
                />
                <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: '#94A3B8' }} axisLine={false} tickLine={false} />
                <Tooltip content={<DarkTooltip />} />
                <Bar dataKey="count" name="模型数" radius={[6, 6, 0, 0]} barSize={24}>
                  {modelBarData.map((entry) => (
                    <Cell key={entry.key} fill={entry.color} />
                  ))}
                </Bar>
              </BarChart>
            </ResponsiveContainer>
          </div>

          <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t border-slate-100 pt-3">
            {data.provider_distribution.length > 0 ? (
              data.provider_distribution.map((p) => (
                <span
                  key={p.key}
                  className="inline-flex items-center gap-1 rounded-full bg-[#F1F5F9] px-2.5 py-0.5 text-[11px] font-medium text-[#334155]"
                >
                  {PROVIDER_LABELS[p.key] ?? p.key}
                  <strong className="font-mono text-[#1D4ED8]">{p.count}</strong>
                </span>
              ))
            ) : (
              <span className="text-[11px] text-[#94A3B8]">尚未接入任何模型平台</span>
            )}
          </div>
        </div>

        {/* 高活跃用户 Top 5 榜单 */}
        <div className="flex flex-col justify-between rounded-2xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-4">
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Flame className="size-4 text-rose-500" />
              <h2 className="text-sm font-semibold text-[#0F172A]">活跃用户 Top 5</h2>
            </div>
            <span className="text-xs text-[#64748B]">按对话执行量</span>
          </div>

          {data.top_active_users.length === 0 ? (
            <div className="flex flex-1 items-center justify-center py-10 text-xs text-[#94A3B8]">
              暂无用户使用记录
            </div>
          ) : (
            <div className="space-y-3">
              {data.top_active_users.map((u, idx) => {
                const widthPct = Math.max(4, Math.round((u.run_count / topUserMaxRuns) * 100));
                return (
                  <div key={u.user_id} className="space-y-1">
                    <div className="flex items-center justify-between text-xs">
                      <div className="flex min-w-0 items-center gap-2">
                        <span
                          className={cn(
                            'inline-flex size-5 shrink-0 items-center justify-center rounded-full font-mono text-[10px] font-bold',
                            idx === 0
                              ? 'bg-amber-100 text-amber-700'
                              : idx === 1
                                ? 'bg-slate-200 text-slate-700'
                                : idx === 2
                                  ? 'bg-orange-100 text-orange-700'
                                  : 'bg-slate-100 text-slate-500',
                          )}
                        >
                          {idx + 1}
                        </span>
                        <span className="truncate font-medium text-[#0F172A]">{u.username}</span>
                      </div>
                      <span className="shrink-0 font-mono text-[11px] text-[#475569]">
                        <strong className="text-[#0F172A]">{formatNumber(u.run_count)}</strong> 次对话 ·{' '}
                        {formatNumber(u.thread_count)} 会话 · {formatNumber(u.kb_count)} 库
                      </span>
                    </div>
                    <div className="h-1.5 overflow-hidden rounded-full bg-[#F1F5F9]">
                      <div
                        className={cn(
                          'h-full rounded-full transition-all',
                          idx === 0 ? 'bg-[#2563EB]' : 'bg-[#60A5FA]',
                        )}
                        style={{ width: `${widthPct}%` }}
                      />
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          <div className="mt-3 flex items-center justify-between border-t border-slate-100 pt-3 text-[11px] text-[#64748B]">
            <span>
              总会话 <strong className="font-mono text-[#0F172A]">{formatNumber(data.totals.total_threads)}</strong>
            </span>
            <span>
              活跃登录 <strong className="font-mono text-[#0F172A]">{formatNumber(data.realtime.active_sessions)}</strong>
            </span>
            <span>
              发信邮箱 <strong className="font-mono text-[#0F172A]">{formatNumber(data.totals.enabled_mail_accounts)}</strong>
            </span>
          </div>
        </div>
      </div>
    </>
  );
}
