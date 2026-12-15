// 数据大屏概览图表区：主交互趋势图、对话执行状态分布、RAG 入库流水线、模型资产分布与活跃用户 Top 5（暖色调双主题）。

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

const CHART_CARD_CLASS =
  'flex flex-col justify-between rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle sm:p-5 dark:bg-surface-container-low';

export function AnalyticsOverviewCharts({
  data,
  series,
  successRateNum,
}: AnalyticsOverviewChartsProps) {
  const [metricTab, setMetricTab] = useState<ChartMetricTab>('runs');

  const runPieData = useMemo(() => {
    const b = data.run_status_breakdown;
    return [
      { key: 'completed', name: '成功完成', value: b.completed, color: 'var(--color-success)' },
      { key: 'interrupted', name: '人工中断', value: b.interrupted, color: 'var(--color-warning)' },
      { key: 'cancelled', name: '用户取消', value: b.cancelled, color: 'var(--color-outline)' },
      { key: 'error', name: '异常失败', value: b.error, color: 'var(--color-error)' },
      { key: 'running', name: '执行中', value: b.running, color: 'var(--color-primary)' },
    ];
  }, [data]);

  const docPipelineData = useMemo(() => {
    const d = data.document_status_breakdown;
    return [
      { name: '已就绪', count: d.ready, color: 'var(--color-success)' },
      { name: '入库中', count: d.processing, color: 'var(--color-primary)' },
      { name: '待入库', count: d.uploaded, color: 'var(--color-warning)' },
      { name: '解析失败', count: d.failed, color: 'var(--color-error)' },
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
        <div className="rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle sm:p-5 lg:col-span-8 dark:bg-surface-container-low">
          <div className="mb-4 flex flex-col gap-2.5 sm:flex-row sm:items-center sm:justify-between">
            <div className="inline-flex flex-wrap gap-1 rounded-full border border-outline-variant/60 bg-surface-container p-1">
              {METRIC_TABS.map((tab) => (
                <button
                  key={tab.key}
                  type="button"
                  onClick={() => setMetricTab(tab.key)}
                  className={cn(
                    'cursor-pointer rounded-full px-3 py-1.5 text-xs font-medium transition-all',
                    metricTab === tab.key
                      ? 'bg-surface-container-lowest text-primary shadow-subtle dark:bg-surface-container-high'
                      : 'text-on-surface-variant hover:text-on-surface',
                  )}
                >
                  {tab.label}
                </button>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-3.5 text-xs text-on-surface-variant">
              {metricTab === 'runs' && (
                <>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-primary" />对话总量
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-success" />成功完成
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-error" />异常失败
                  </span>
                </>
              )}
              {metricTab === 'users' && (
                <>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-primary" />日活 DAU
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-[#C47B3E]" />新增注册
                  </span>
                </>
              )}
              {metricTab === 'throughput' && (
                <>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-primary" />API 请求
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-warning" />文档上传
                  </span>
                  <span className="inline-flex items-center gap-1.5">
                    <span className="size-2.5 rounded-full bg-success" />邮件发信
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
                      <stop offset="0%" stopColor="var(--color-primary)" stopOpacity={0.24} />
                      <stop offset="100%" stopColor="var(--color-primary)" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--color-outline-variant)" vertical={false} />
                  <XAxis dataKey="shortDate" tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                  <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                  <Tooltip content={<DarkTooltip />} />
                  <Area type="monotone" dataKey="chat_runs" name="对话总量" stroke="var(--color-primary)" strokeWidth={2.2} fill="url(#area-runs)" />
                  <Line type="monotone" dataKey="chat_runs_completed" name="成功完成" stroke="var(--color-success)" strokeWidth={2} dot={false} />
                  <Bar dataKey="chat_runs_failed" name="异常失败" fill="var(--color-error)" barSize={10} radius={[4, 4, 0, 0]} />
                </ComposedChart>
              ) : metricTab === 'users' ? (
                <ComposedChart data={series} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
                  <defs>
                    <linearGradient id="area-users" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="var(--color-primary)" stopOpacity={0.24} />
                      <stop offset="100%" stopColor="var(--color-primary)" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--color-outline-variant)" vertical={false} />
                  <XAxis dataKey="shortDate" tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                  <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                  <Tooltip content={<DarkTooltip />} />
                  <Area type="monotone" dataKey="active_users" name="日活 DAU" stroke="var(--color-primary)" strokeWidth={2.2} fill="url(#area-users)" />
                  <Bar dataKey="new_users" name="新增注册" fill="#C47B3E" barSize={14} radius={[4, 4, 0, 0]} />
                </ComposedChart>
              ) : (
                <ComposedChart data={series} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
                  <defs>
                    <linearGradient id="area-throughput" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="var(--color-primary)" stopOpacity={0.24} />
                      <stop offset="100%" stopColor="var(--color-primary)" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--color-outline-variant)" vertical={false} />
                  <XAxis dataKey="shortDate" tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                  <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                  <Tooltip content={<DarkTooltip />} />
                  <Area type="monotone" dataKey="api_requests" name="API 请求" stroke="var(--color-primary)" strokeWidth={2.2} fill="url(#area-throughput)" />
                  <Bar dataKey="documents_uploaded" name="文档上传" fill="var(--color-warning)" barSize={10} radius={[4, 4, 0, 0]} />
                  <Line type="monotone" dataKey="mail_sent" name="邮件发信" stroke="var(--color-success)" strokeWidth={2} dot={false} />
                </ComposedChart>
              )}
            </ResponsiveContainer>
          </div>
        </div>

        {/* 对话执行健康分布（Recharts Donut） */}
        <div className={cn(CHART_CARD_CLASS, 'lg:col-span-4')}>
          <div className="flex items-center justify-between">
            <h2 className="font-headline text-sm font-semibold text-on-surface">对话执行状态分布</h2>
            <span className="font-mono text-xs tabular-nums text-on-surface-variant">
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
                      : [{ name: '暂无数据', value: 1, color: 'var(--color-surface-container-high)' }]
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
                    : [{ name: '暂无数据', value: 1, color: 'var(--color-surface-container-high)' }]
                  ).map((entry) => (
                    <Cell key={entry.name} fill={entry.color} />
                  ))}
                </Pie>
                {data.totals.total_runs > 0 && <Tooltip content={<DarkTooltip />} />}
              </PieChart>
            </ResponsiveContainer>
            <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
              <span className="font-mono text-2xl font-bold tabular-nums text-on-surface">{successRateNum}%</span>
              <span className="text-[11px] text-on-surface-variant">执行成功率</span>
            </div>
          </div>

          <div className="space-y-2">
            {runPieData.map((seg) => {
              const pct = data.totals.total_runs > 0 ? Math.round((seg.value / data.totals.total_runs) * 100) : 0;
              return (
                <div key={seg.key} className="flex items-center justify-between text-xs">
                  <span className="flex items-center gap-2 text-on-surface-variant">
                    <span className="size-2 rounded-full" style={{ backgroundColor: seg.color }} />
                    {seg.name}
                  </span>
                  <span className="font-mono tabular-nums text-on-surface">
                    {formatNumber(seg.value)}{' '}
                    <span className="text-[11px] text-on-surface-variant">({pct}%)</span>
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </div>

      {/* 第三排：AI 业务深度洞察（3 等分：RAG 入库流水线 + 模型资产分布 + 活跃用户 Top 5） */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
        <div className={cn(CHART_CARD_CLASS, 'lg:col-span-4')}>
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Database className="size-4 text-warning" />
              <h2 className="font-headline text-sm font-semibold text-on-surface">RAG 知识库入库状态</h2>
            </div>
            <span className="text-xs text-on-surface-variant">{formatNumber(data.totals.total_knowledge_bases)} 个库</span>
          </div>

          <div className="h-44 w-full">
            <ResponsiveContainer width="100%" height="100%">
              <BarChart data={docPipelineData} layout="vertical" margin={{ top: 4, right: 16, left: 4, bottom: 4 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--color-outline-variant)" horizontal={false} />
                <XAxis type="number" allowDecimals={false} tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                <YAxis type="category" dataKey="name" width={60} tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                <Tooltip content={<DarkTooltip />} />
                <Bar dataKey="count" name="文档数" radius={[0, 6, 6, 0]} barSize={18}>
                  {docPipelineData.map((entry) => (
                    <Cell key={entry.name} fill={entry.color} />
                  ))}
                </Bar>
              </BarChart>
            </ResponsiveContainer>
          </div>

          <div className="mt-3 grid grid-cols-3 gap-2 border-t border-outline-variant/60 pt-3 text-center">
            <div className="rounded-xl bg-surface-container-low py-1.5 dark:bg-surface-container">
              <p className="text-[10px] text-on-surface-variant">父章节块</p>
              <p className="font-mono text-xs font-semibold tabular-nums text-on-surface">
                {formatNumber(data.totals.total_parent_chunks)}
              </p>
            </div>
            <div className="rounded-xl bg-surface-container-low py-1.5 dark:bg-surface-container">
              <p className="text-[10px] text-on-surface-variant">子向量块</p>
              <p className="font-mono text-xs font-semibold tabular-nums text-on-surface">
                {formatNumber(data.totals.total_child_chunks)}
              </p>
            </div>
            <div className="rounded-xl bg-surface-container-low py-1.5 dark:bg-surface-container">
              <p className="text-[10px] text-on-surface-variant">文档体积</p>
              <p className="font-mono text-xs font-semibold tabular-nums text-on-surface">
                {formatBytes(data.totals.total_storage_bytes)}
              </p>
            </div>
          </div>
        </div>

        <div className={cn(CHART_CARD_CLASS, 'lg:col-span-4')}>
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Cpu className="size-4 text-primary" />
              <h2 className="font-headline text-sm font-semibold text-on-surface">模型资产分布</h2>
            </div>
            <span className="text-xs text-on-surface-variant">
              {formatNumber(data.totals.total_models)} 模型 · {formatNumber(data.totals.total_platforms)} 平台
            </span>
          </div>

          <div className="h-44 w-full">
            <ResponsiveContainer width="100%" height="100%">
              <BarChart data={modelBarData} margin={{ top: 8, right: 8, left: -20, bottom: 0 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--color-outline-variant)" vertical={false} />
                <XAxis
                  dataKey="name"
                  tick={{ fontSize: 10, fill: 'var(--color-on-surface-variant)' }}
                  axisLine={false}
                  tickLine={false}
                  interval={0}
                  tickFormatter={(v: string) => v.split(' ')[0]}
                />
                <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: 'var(--color-on-surface-variant)' }} axisLine={false} tickLine={false} />
                <Tooltip content={<DarkTooltip />} />
                <Bar dataKey="count" name="模型数" radius={[6, 6, 0, 0]} barSize={24}>
                  {modelBarData.map((entry) => (
                    <Cell key={entry.key} fill={entry.color} />
                  ))}
                </Bar>
              </BarChart>
            </ResponsiveContainer>
          </div>

          <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t border-outline-variant/60 pt-3">
            {data.provider_distribution.length > 0 ? (
              data.provider_distribution.map((p) => (
                <span
                  key={p.key}
                  className="inline-flex items-center gap-1 rounded-full bg-surface-container px-2.5 py-0.5 text-[11px] font-medium text-on-surface"
                >
                  {PROVIDER_LABELS[p.key] ?? p.key}
                  <strong className="font-mono tabular-nums text-primary">{p.count}</strong>
                </span>
              ))
            ) : (
              <span className="text-[11px] text-on-surface-variant">尚未接入任何模型平台</span>
            )}
          </div>
        </div>

        <div className={cn(CHART_CARD_CLASS, 'lg:col-span-4')}>
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Flame className="size-4 text-primary" />
              <h2 className="font-headline text-sm font-semibold text-on-surface">活跃用户 Top 5</h2>
            </div>
            <span className="text-xs text-on-surface-variant">按对话执行量</span>
          </div>

          {data.top_active_users.length === 0 ? (
            <div className="flex flex-1 items-center justify-center py-10 text-xs text-on-surface-variant">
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
                              ? 'bg-primary/18 text-primary'
                              : idx === 1
                                ? 'bg-warning/18 text-warning'
                                : idx === 2
                                  ? 'bg-success/18 text-success'
                                  : 'bg-surface-container text-on-surface-variant',
                          )}
                        >
                          {idx + 1}
                        </span>
                        <span className="truncate font-medium text-on-surface">{u.username}</span>
                      </div>
                      <span className="shrink-0 font-mono text-[11px] tabular-nums text-on-surface-variant">
                        <strong className="text-on-surface">{formatNumber(u.run_count)}</strong> 次对话 ·{' '}
                        {formatNumber(u.thread_count)} 会话 · {formatNumber(u.kb_count)} 库
                      </span>
                    </div>
                    <div className="h-1.5 overflow-hidden rounded-full bg-surface-container">
                      <div
                        className={cn(
                          'h-full rounded-full transition-all',
                          idx === 0 ? 'bg-primary' : 'bg-primary/65',
                        )}
                        style={{ width: `${widthPct}%` }}
                      />
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          <div className="mt-3 flex items-center justify-between border-t border-outline-variant/60 pt-3 text-[11px] text-on-surface-variant">
            <span>
              总会话 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.totals.total_threads)}</strong>
            </span>
            <span>
              活跃登录 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.realtime.active_sessions)}</strong>
            </span>
            <span>
              发信邮箱 <strong className="font-mono tabular-nums text-on-surface">{formatNumber(data.totals.enabled_mail_accounts)}</strong>
            </span>
          </div>
        </div>
      </div>
    </>
  );
}
