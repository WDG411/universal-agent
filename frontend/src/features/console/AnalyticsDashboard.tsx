// 系统控制台数据大屏：顶部采用「数据概览 / 运行明细」Tab 切换，
// 概览页基于 Recharts 呈现核心 KPI、组合趋势、执行分布、RAG 流水线、模型资产与活跃用户榜；
// 明细页复用系统统一 DataTable 组件提供排序、搜索与分页。

import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import {
  Activity,
  BarChart3,
  Cpu,
  Database,
  Flame,
  MessageSquare,
  RefreshCw,
  TableProperties,
  TrendingDown,
  TrendingUp,
  Zap,
} from 'lucide-react';
import {
  Area,
  AreaChart,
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
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { cn } from '@/shared/lib/cn';
import { formatNumber, formatTime } from '@/shared/lib/format';
import {
  type AnalyticsRangeDays,
  type DailyMetricPoint,
  useConsoleAnalytics,
  useForceRefreshAnalytics,
} from './analyticsApi';

type DashboardTab = 'overview' | 'details';
type ChartMetricTab = 'runs' | 'users' | 'throughput';

const RANGE_OPTIONS: readonly { value: AnalyticsRangeDays; label: string }[] = [
  { value: 7, label: '近 7 天' },
  { value: 14, label: '近 14 天' },
  { value: 30, label: '近 30 天' },
];

const METRIC_TABS: readonly { key: ChartMetricTab; label: string }[] = [
  { key: 'runs', label: '对话执行与完成' },
  { key: 'users', label: '用户活跃与增长' },
  { key: 'throughput', label: 'API 吞吐与文档' },
];

const MODEL_KIND_META: Record<string, { label: string; color: string }> = {
  chat: { label: '对话 Chat', color: '#2563EB' },
  embedding: { label: '向量 Embed', color: '#8B5CF6' },
  rerank: { label: '精排 Rerank', color: '#0EA5E9' },
  asr: { label: '语音识别 ASR', color: '#10B981' },
  tts: { label: '语音合成 TTS', color: '#F59E0B' },
};

const PROVIDER_LABELS: Record<string, string> = {
  dashscope: '阿里百炼',
  openai: 'OpenAI',
  deepseek: 'DeepSeek',
  ollama: 'Ollama',
};

function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatDuration(ms: number): string {
  if (ms <= 0) return '—';
  if (ms < 1000) return `${ms} ms`;
  return `${(ms / 1000).toFixed(2)} s`;
}

function computeDeltaPercent(current: number, previous: number): number | null {
  if (previous <= 0 && current <= 0) return 0;
  if (previous <= 0) return null;
  return Math.round(((current - previous) / previous) * 100);
}

function DeltaBadge({ delta, suffix = '较昨日' }: { delta: number | null; suffix?: string }) {
  if (delta === null) {
    return (
      <span className="inline-flex items-center gap-0.5 rounded-full bg-blue-50 px-2 py-0.5 text-[11px] font-medium text-blue-700">
        新增
      </span>
    );
  }
  if (delta === 0) {
    return (
      <span className="inline-flex items-center rounded-full bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-500">
        持平
      </span>
    );
  }
  const positive = delta > 0;
  return (
    <span
      className={cn(
        'inline-flex items-center gap-0.5 rounded-full px-2 py-0.5 text-[11px] font-medium',
        positive ? 'bg-emerald-50 text-emerald-700' : 'bg-rose-50 text-rose-700',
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

function DarkTooltip({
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
    <div className="rounded-xl border border-slate-700/80 bg-[#0F172A]/95 px-3.5 py-2.5 text-xs text-white shadow-xl backdrop-blur-sm">
      {label && <p className="mb-1.5 font-mono text-[11px] font-medium text-slate-300">{label}</p>}
      <div className="space-y-1">
        {payload.map((entry, idx) => (
          <div key={`${entry.name ?? idx}`} className="flex items-center justify-between gap-5">
            <span className="flex items-center gap-1.5 text-slate-200">
              <span
                className="inline-block size-2 rounded-full"
                style={{ backgroundColor: entry.color || '#60A5FA' }}
              />
              {entry.name}
            </span>
            <span className="font-mono font-semibold text-white">
              {formatNumber(Number(entry.value ?? 0))}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function AnalyticsDashboard() {
  const [activeTab, setActiveTab] = useState<DashboardTab>('overview');
  const [days, setDays] = useState<AnalyticsRangeDays>(14);
  const [metricTab, setMetricTab] = useState<ChartMetricTab>('runs');

  const { data, isLoading, isError } = useConsoleAnalytics(days);
  const refreshMutation = useForceRefreshAnalytics(days);

  const seriesWithShortDate = useMemo(
    () =>
      (data?.daily_series ?? []).map((pt) => ({
        ...pt,
        shortDate: pt.date.slice(5),
      })),
    [data],
  );

  // 倒序供「运行明细」DataTable 展示（最新日期在前）
  const detailRows = useMemo(() => [...(data?.daily_series ?? [])].reverse(), [data]);

  const periodStats = useMemo(() => {
    const list: DailyMetricPoint[] = data?.daily_series ?? [];
    const todayPt = list[list.length - 1];
    const yestPt = list[list.length - 2];

    const sum = (key: keyof DailyMetricPoint) =>
      list.reduce((acc, item) => acc + Number(item[key] ?? 0), 0);

    const periodRuns = sum('chat_runs');
    const periodApi = sum('api_requests');
    const periodMailSent = sum('mail_sent');
    const periodMailFailed = sum('mail_failed');
    const mailTotal = periodMailSent + periodMailFailed;
    const mailRate = mailTotal > 0 ? Math.round((periodMailSent / mailTotal) * 100) : 100;

    return {
      periodRuns,
      periodApi,
      periodMailSent,
      mailRate,
      dauDelta: todayPt && yestPt ? computeDeltaPercent(todayPt.active_users, yestPt.active_users) : 0,
      runsDelta: todayPt && yestPt ? computeDeltaPercent(todayPt.chat_runs, yestPt.chat_runs) : 0,
      apiDelta: todayPt && yestPt ? computeDeltaPercent(todayPt.api_requests, yestPt.api_requests) : 0,
    };
  }, [data]);

  const successRateNum = useMemo(() => {
    if (!data) return 100;
    const finished = data.run_status_breakdown.completed + data.run_status_breakdown.error;
    if (finished === 0) return 100;
    return Number(((data.run_status_breakdown.completed / finished) * 100).toFixed(1));
  }, [data]);

  const docReadyRate = useMemo(() => {
    if (!data || data.totals.total_documents === 0) return 100;
    return Math.round((data.totals.ready_documents / data.totals.total_documents) * 100);
  }, [data]);

  const runPieData = useMemo(() => {
    if (!data) return [];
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
    if (!data) return [];
    const d = data.document_status_breakdown;
    return [
      { name: '已就绪', count: d.ready, color: '#10B981' },
      { name: '入库中', count: d.processing, color: '#2563EB' },
      { name: '待入库', count: d.uploaded, color: '#F59E0B' },
      { name: '解析失败', count: d.failed, color: '#EF4444' },
    ];
  }, [data]);

  const modelBarData = useMemo(() => {
    if (!data) return [];
    const map = new Map(data.model_kind_distribution.map((item) => [item.key, item.count]));
    return Object.entries(MODEL_KIND_META).map(([key, meta]) => ({
      key,
      name: meta.label,
      count: map.get(key) ?? 0,
      color: meta.color,
    }));
  }, [data]);

  const topUserMaxRuns = useMemo(() => {
    const users = data?.top_active_users ?? [];
    return Math.max(1, ...users.map((u) => u.run_count));
  }, [data]);

  // 系统统一 DataTable 列定义（运行明细 Tab）
  const detailColumns = useMemo<ColumnDef<DailyMetricPoint, unknown>[]>(
    () => [
      {
        id: 'date',
        header: '日期',
        accessorKey: 'date',
        enableSorting: true,
        meta: { widthClass: 'w-[14%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs font-medium text-[#0F172A]">{row.original.date}</span>
        ),
      },
      {
        id: 'active_users',
        header: '日活 DAU',
        accessorKey: 'active_users',
        enableSorting: true,
        meta: { widthClass: 'w-[10%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#334155]">{formatNumber(row.original.active_users)}</span>
        ),
      },
      {
        id: 'new_users',
        header: '新增用户',
        accessorKey: 'new_users',
        enableSorting: true,
        meta: { widthClass: 'w-[10%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#334155]">{formatNumber(row.original.new_users)}</span>
        ),
      },
      {
        id: 'chat_runs',
        header: '对话总量',
        accessorKey: 'chat_runs',
        enableSorting: true,
        meta: { widthClass: 'w-[11%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs font-semibold text-[#0F172A]">
            {formatNumber(row.original.chat_runs)}
          </span>
        ),
      },
      {
        id: 'success_rate',
        header: '成功率',
        enableSorting: false,
        meta: { widthClass: 'w-[11%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const finished = row.original.chat_runs_completed + row.original.chat_runs_failed;
          if (finished === 0) return <span className="font-mono text-xs text-[#94A3B8]">—</span>;
          const rate = Math.round((row.original.chat_runs_completed / finished) * 100);
          return (
            <span
              className={cn(
                'inline-block rounded-full px-2 py-0.5 font-mono text-[11px] font-medium',
                rate >= 95
                  ? 'bg-emerald-50 text-emerald-700'
                  : rate >= 80
                    ? 'bg-amber-50 text-amber-700'
                    : 'bg-rose-50 text-rose-700',
              )}
            >
              {rate}%
            </span>
          );
        },
      },
      {
        id: 'chat_runs_failed',
        header: '异常失败',
        accessorKey: 'chat_runs_failed',
        enableSorting: true,
        meta: { widthClass: 'w-[10%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span
            className={cn(
              'font-mono text-xs',
              row.original.chat_runs_failed > 0 ? 'font-medium text-rose-600' : 'text-[#94A3B8]',
            )}
          >
            {formatNumber(row.original.chat_runs_failed)}
          </span>
        ),
      },
      {
        id: 'documents_uploaded',
        header: '文档上传',
        accessorKey: 'documents_uploaded',
        enableSorting: true,
        meta: { widthClass: 'w-[11%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#334155]">
            {formatNumber(row.original.documents_uploaded)}
          </span>
        ),
      },
      {
        id: 'mail_sent',
        header: '邮件发信',
        accessorKey: 'mail_sent',
        enableSorting: true,
        meta: { widthClass: 'w-[11%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#334155]">{formatNumber(row.original.mail_sent)}</span>
        ),
      },
      {
        id: 'api_requests',
        header: 'API 请求',
        accessorKey: 'api_requests',
        enableSorting: true,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#334155]">{formatNumber(row.original.api_requests)}</span>
        ),
      },
    ],
    [],
  );

  const getDetailRowId = useCallback((row: DailyMetricPoint) => row.date, []);
  const detailSearchText = useCallback((row: DailyMetricPoint) => row.date, []);

  return (
    <div className="space-y-5">
      {/* 顶部栏：左侧 Tab 切换（数据概览 / 运行明细），右侧时间窗口与刷新 */}
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div
          role="tablist"
          aria-label="数据大屏视图切换"
          className="inline-flex w-fit items-center gap-1 rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-1"
        >
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'overview'}
            onClick={() => setActiveTab('overview')}
            className={cn(
              'inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition-all',
              activeTab === 'overview'
                ? 'bg-white text-[#0F172A] shadow-xs ring-1 ring-slate-200/70'
                : 'text-[#64748B] hover:text-[#0F172A]',
            )}
          >
            <BarChart3 className="size-3.5" />
            数据概览
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'details'}
            onClick={() => setActiveTab('details')}
            className={cn(
              'inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition-all',
              activeTab === 'details'
                ? 'bg-white text-[#0F172A] shadow-xs ring-1 ring-slate-200/70'
                : 'text-[#64748B] hover:text-[#0F172A]',
            )}
          >
            <TableProperties className="size-3.5" />
            运行明细
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-1">
            {RANGE_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                onClick={() => setDays(opt.value)}
                className={cn(
                  'cursor-pointer rounded-lg px-3 py-1 text-xs font-medium transition-all',
                  days === opt.value
                    ? 'bg-white text-[#0F172A] shadow-xs ring-1 ring-slate-200/70'
                    : 'text-[#64748B] hover:text-[#0F172A]',
                )}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <button
            type="button"
            disabled={refreshMutation.isPending}
            title={data?.generated_at ? `最近更新：${formatTime(data.generated_at)}` : '刷新数据'}
            onClick={() => refreshMutation.mutate()}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-[#E2E8F0] bg-white px-3 py-1.5 text-xs font-medium text-[#334155] shadow-2xs transition-colors hover:bg-[#F8FAFC] disabled:opacity-50"
          >
            <RefreshCw className={cn('size-3.5', refreshMutation.isPending && 'animate-spin')} />
            刷新
          </button>
        </div>
      </div>

      {isLoading && !data ? (
        <div className="space-y-4">
          <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 xl:grid-cols-4">
            {[1, 2, 3, 4].map((i) => (
              <div key={i} className="h-36 animate-pulse rounded-2xl border border-[#E2E8F0] bg-white" />
            ))}
          </div>
          <div className="h-80 animate-pulse rounded-2xl border border-[#E2E8F0] bg-white" />
        </div>
      ) : isError || !data ? (
        <div className="rounded-2xl border border-red-200 bg-red-50/80 p-6 text-center text-sm text-red-700">
          数据大屏加载失败，请确认后端服务与数据库连接正常后重试。
        </div>
      ) : activeTab === 'details' ? (
        <DataTable
          label="逐日运行明细"
          data={detailRows}
          columns={detailColumns}
          getRowId={getDetailRowId}
          searchText={detailSearchText}
          searchPlaceholder="搜索日期（如 2026-12）"
          minTableWidthClass="min-w-[780px]"
        />
      ) : (
        <>
          {/* 第一排：4 张带环比徽章 + Recharts Sparkline 的高密度 KPI 卡片 */}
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
                  <AreaChart data={seriesWithShortDate} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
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
                  <AreaChart data={seriesWithShortDate} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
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
                  <BarChart data={seriesWithShortDate} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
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
                  <AreaChart data={seriesWithShortDate} margin={{ top: 2, right: 2, bottom: 0, left: 2 }}>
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
                    <ComposedChart data={seriesWithShortDate} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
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
                    <ComposedChart data={seriesWithShortDate} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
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
                    <ComposedChart data={seriesWithShortDate} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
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
      )}
    </div>
  );
}
