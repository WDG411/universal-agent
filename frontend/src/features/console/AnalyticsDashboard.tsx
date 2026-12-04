// 系统控制台数据大屏：融合 PostgreSQL 长期日聚合指标与 Redis 实时引擎，响应式适配桌面与移动端。

import { useMemo, useState } from 'react';
import {
  Activity,
  Database,
  FileText,
  Mail,
  Megaphone,
  MessageSquare,
  RefreshCw,
  Server,
  Users,
  Zap,
} from 'lucide-react';
import { cn } from '@/shared/lib/cn';
import {
  type AnalyticsRangeDays,
  type DailyMetricPoint,
  type RunStatusBreakdown,
  useConsoleAnalytics,
  useForceRefreshAnalytics,
} from './analyticsApi';

type ChartMetricTab = 'runs' | 'users' | 'throughput';

const RANGE_OPTIONS: readonly { value: AnalyticsRangeDays; label: string }[] = [
  { value: 7, label: '近 7 天' },
  { value: 14, label: '近 14 天' },
  { value: 30, label: '近 30 天' },
];

const METRIC_TABS: readonly { key: ChartMetricTab; label: string }[] = [
  { key: 'runs', label: '对话执行趋势' },
  { key: 'users', label: '用户活跃趋势' },
  { key: 'throughput', label: '系统吞吐趋势' },
];

function formatNumber(n: number): string {
  return new Intl.NumberFormat('zh-CN').format(n);
}

function formatShortDate(iso: string): string {
  const parts = iso.split('-');
  return parts.length === 3 ? `${parts[1]}/${parts[2]}` : iso;
}

function formatTime(iso?: string): string {
  if (!iso) return '--';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '--';
  return d.toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

interface SeriesLine {
  key: keyof DailyMetricPoint;
  label: string;
  color: string;
  fill: string;
}

const SERIES_BY_TAB: Record<ChartMetricTab, readonly SeriesLine[]> = {
  runs: [
    { key: 'chat_runs', label: '对话总量', color: '#2563EB', fill: 'rgba(37, 99, 235, 0.14)' },
    { key: 'chat_runs_completed', label: '成功完成', color: '#10B981', fill: 'rgba(16, 185, 129, 0.10)' },
    { key: 'chat_runs_failed', label: '执行失败', color: '#EF4444', fill: 'rgba(239, 68, 68, 0.08)' },
  ],
  users: [
    { key: 'active_users', label: '日活 DAU', color: '#2563EB', fill: 'rgba(37, 99, 235, 0.15)' },
    { key: 'new_users', label: '新增注册', color: '#8B5CF6', fill: 'rgba(139, 92, 246, 0.12)' },
  ],
  throughput: [
    { key: 'api_requests', label: 'API 请求', color: '#0EA5E9', fill: 'rgba(14, 165, 233, 0.15)' },
    { key: 'documents_uploaded', label: '文档上传', color: '#F59E0B', fill: 'rgba(245, 158, 11, 0.12)' },
    { key: 'mail_sent', label: '邮件发信', color: '#10B981', fill: 'rgba(16, 185, 129, 0.10)' },
  ],
};

function TrendAreaChart({
  data,
  series,
}: {
  data: DailyMetricPoint[];
  series: readonly SeriesLine[];
}) {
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
        {/* 横向网格线与 Y 轴刻度 */}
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

        {/* 面积与折线 */}
        {series.map((s) => {
          if (data.length === 0) return null;
          const coords = data.map((p, i) => ({
            x: xFor(i),
            y: yFor(Number(p[s.key] ?? 0)),
          }));
          const linePath = coords.map((c, i) => `${i === 0 ? 'M' : 'L'}${c.x},${c.y}`).join(' ');
          const areaPath = `${linePath} L${coords[coords.length - 1].x},${pad.top + plotH} L${coords[0].x},${pad.top + plotH} Z`;
          return (
            <g key={s.key}>
              <path d={areaPath} fill={s.fill} />
              <path d={linePath} fill="none" stroke={s.color} strokeWidth={2.2} strokeLinejoin="round" />
            </g>
          );
        })}

        {/* 悬停准星与数据点 */}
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
                key={s.key}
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

        {/* X 轴日期标签 */}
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

        {/* 交互热区 */}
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

      {/* 悬停详情卡片 */}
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
              <div key={s.key} className="flex items-center justify-between gap-4">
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

function RunStatusDonut({ breakdown }: { breakdown: RunStatusBreakdown }) {
  const segments = [
    { key: 'completed', label: '成功完成', value: breakdown.completed, color: '#10B981' },
    { key: 'interrupted', label: '人工中断', value: breakdown.interrupted, color: '#F59E0B' },
    { key: 'cancelled', label: '已取消', value: breakdown.cancelled, color: '#94A3B8' },
    { key: 'error', label: '异常失败', value: breakdown.error, color: '#EF4444' },
    { key: 'running', label: '运行中', value: breakdown.running, color: '#2563EB' },
  ];
  const total = segments.reduce((sum, item) => sum + item.value, 0);
  const radius = 52;
  const circumference = 2 * Math.PI * radius;

  const arcSegments = segments.reduce<
    Array<(typeof segments)[number] & { dashLen: number; dashOffset: number }>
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
          <span className="text-[11px] text-[#64748B]">累计执行</span>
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

export function AnalyticsDashboard() {
  const [days, setDays] = useState<AnalyticsRangeDays>(14);
  const [metricTab, setMetricTab] = useState<ChartMetricTab>('runs');

  const { data, isLoading, isError } = useConsoleAnalytics(days);
  const refreshMutation = useForceRefreshAnalytics(days);

  const successRate = useMemo(() => {
    if (!data) return '0.0%';
    const finished = data.run_status_breakdown.completed + data.run_status_breakdown.error;
    if (finished === 0) return '100.0%';
    return `${((data.run_status_breakdown.completed / finished) * 100).toFixed(1)}%`;
  }, [data]);

  const docReadyRate = useMemo(() => {
    if (!data || data.totals.total_documents === 0) return 0;
    return Math.round((data.totals.ready_documents / data.totals.total_documents) * 100);
  }, [data]);

  const activeUserRate = useMemo(() => {
    if (!data || data.totals.total_users === 0) return 0;
    return Math.round((data.totals.active_users / data.totals.total_users) * 100);
  }, [data]);

  return (
    <div className="space-y-5">
      {/* 顶部栏：标题、Redis 实时状态、时间窗口与强制同步 */}
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="text-lg font-semibold text-[#0F172A] sm:text-xl">系统数据大屏</h1>
            {data && (
              <span
                className={cn(
                  'inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-medium',
                  data.realtime.redis_connected
                    ? 'bg-emerald-50 text-emerald-700 ring-1 ring-emerald-200'
                    : 'bg-amber-50 text-amber-700 ring-1 ring-amber-200',
                )}
              >
                <span
                  className={cn(
                    'size-1.5 rounded-full',
                    data.realtime.redis_connected ? 'animate-pulse bg-emerald-500' : 'bg-amber-500',
                  )}
                />
                {data.realtime.redis_connected ? 'Redis 实时引擎在线' : 'Redis 降级（仅 PG）'}
              </span>
            )}
          </div>
          <p className="mt-0.5 text-xs text-[#64748B]">
            PostgreSQL 长期持久化指标（system.daily_metrics）与 Redis 实时计数融合 · 更新于 {formatTime(data?.generated_at)}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-lg border border-[#E2E8F0] bg-white p-0.5">
            {RANGE_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                onClick={() => setDays(opt.value)}
                className={cn(
                  'cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors',
                  days === opt.value
                    ? 'bg-[#1D4ED8] text-white'
                    : 'text-[#475569] hover:text-[#0F172A]',
                )}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <button
            type="button"
            disabled={refreshMutation.isPending}
            onClick={() => refreshMutation.mutate()}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[#E2E8F0] bg-white px-3 py-1.5 text-xs font-medium text-[#334155] transition-colors hover:bg-[#F8FAFC] disabled:opacity-50"
          >
            <RefreshCw className={cn('size-3.5', refreshMutation.isPending && 'animate-spin')} />
            同步快照
          </button>
        </div>
      </div>

      {isLoading && !data ? (
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          {[1, 2, 3, 4].map((i) => (
            <div key={i} className="h-28 animate-pulse rounded-xl border border-[#E2E8F0] bg-white p-4" />
          ))}
        </div>
      ) : isError || !data ? (
        <div className="rounded-xl border border-red-200 bg-red-50 p-6 text-center text-sm text-red-700">
          数据大屏加载失败，请检查后端服务与数据库状态后重试。
        </div>
      ) : (
        <>
          {/* 核心 KPI 卡片 */}
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-[#64748B]">实时在线（5 分钟）</span>
                <span className="rounded-lg bg-blue-50 p-1.5 text-blue-600">
                  <Activity className="size-4" />
                </span>
              </div>
              <p className="mt-2 font-mono text-2xl font-bold text-[#0F172A]">
                {formatNumber(data.realtime.online_users_5m)}
              </p>
              <p className="mt-1 text-[11px] text-[#64748B]">
                今日 DAU <strong className="text-[#0F172A]">{formatNumber(data.realtime.today_dau)}</strong> · 有效会话{' '}
                <strong className="text-[#0F172A]">{formatNumber(data.realtime.active_sessions)}</strong>
              </p>
            </div>

            <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-[#64748B]">累计注册用户</span>
                <span className="rounded-lg bg-violet-50 p-1.5 text-violet-600">
                  <Users className="size-4" />
                </span>
              </div>
              <p className="mt-2 font-mono text-2xl font-bold text-[#0F172A]">
                {formatNumber(data.totals.total_users)}
              </p>
              <p className="mt-1 text-[11px] text-[#64748B]">
                正常账号 <strong className="text-[#0F172A]">{formatNumber(data.totals.active_users)}</strong>（{activeUserRate}%）
              </p>
            </div>

            <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-[#64748B]">对话执行总量</span>
                <span className="rounded-lg bg-emerald-50 p-1.5 text-emerald-600">
                  <MessageSquare className="size-4" />
                </span>
              </div>
              <p className="mt-2 font-mono text-2xl font-bold text-[#0F172A]">
                {formatNumber(data.totals.total_runs)}
              </p>
              <p className="mt-1 text-[11px] text-[#64748B]">
                今日 <strong className="text-[#0F172A]">{formatNumber(data.realtime.today_chat_runs)}</strong> 次 · 成功率{' '}
                <strong className="text-emerald-600">{successRate}</strong>
              </p>
            </div>

            <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-[#64748B]">今日 API 吞吐</span>
                <span className="rounded-lg bg-sky-50 p-1.5 text-sky-600">
                  <Zap className="size-4" />
                </span>
              </div>
              <p className="mt-2 font-mono text-2xl font-bold text-[#0F172A]">
                {formatNumber(data.realtime.today_api_requests)}
              </p>
              <p className="mt-1 text-[11px] text-[#64748B]">
                知识库 <strong className="text-[#0F172A]">{formatNumber(data.totals.total_knowledge_bases)}</strong> · 会话{' '}
                <strong className="text-[#0F172A]">{formatNumber(data.totals.total_threads)}</strong>
              </p>
            </div>
          </div>

          {/* 主趋势图卡片 */}
          <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5">
            <div className="mb-3 flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
              <div className="inline-flex flex-wrap gap-1 rounded-lg bg-[#F1F5F9] p-1">
                {METRIC_TABS.map((tab) => (
                  <button
                    key={tab.key}
                    type="button"
                    onClick={() => setMetricTab(tab.key)}
                    className={cn(
                      'cursor-pointer rounded-md px-3 py-1 text-xs font-medium transition-colors',
                      metricTab === tab.key
                        ? 'bg-white text-[#0F172A] shadow-2xs'
                        : 'text-[#64748B] hover:text-[#0F172A]',
                    )}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-3 text-xs text-[#475569]">
                {SERIES_BY_TAB[metricTab].map((s) => (
                  <span key={s.key} className="inline-flex items-center gap-1.5">
                    <span className="inline-block size-2.5 rounded-full" style={{ backgroundColor: s.color }} />
                    {s.label}
                  </span>
                ))}
              </div>
            </div>

            <TrendAreaChart data={data.daily_series} series={SERIES_BY_TAB[metricTab]} />
          </div>

          {/* 中排双栏：执行状态分布 + 系统资产健康 */}
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
            <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-5">
              <h2 className="mb-4 text-sm font-semibold text-[#0F172A]">对话执行状态分布</h2>
              <RunStatusDonut breakdown={data.run_status_breakdown} />
            </div>

            <div className="rounded-xl border border-[#E2E8F0] bg-white p-4 shadow-2xs sm:p-5 lg:col-span-7">
              <h2 className="mb-4 text-sm font-semibold text-[#0F172A]">系统资产与基础设施状态</h2>
              <div className="space-y-4">
                <div>
                  <div className="mb-1 flex items-center justify-between text-xs">
                    <span className="flex items-center gap-1.5 text-[#475569]">
                      <FileText className="size-3.5 text-amber-500" />
                      知识库文档就绪率（{formatNumber(data.totals.ready_documents)} / {formatNumber(data.totals.total_documents)}）
                    </span>
                    <span className="font-mono font-semibold text-[#0F172A]">{docReadyRate}%</span>
                  </div>
                  <div className="h-2 overflow-hidden rounded-full bg-[#F1F5F9]">
                    <div
                      className="h-full rounded-full bg-amber-500 transition-all"
                      style={{ width: `${docReadyRate}%` }}
                    />
                  </div>
                </div>

                <div>
                  <div className="mb-1 flex items-center justify-between text-xs">
                    <span className="flex items-center gap-1.5 text-[#475569]">
                      <Users className="size-3.5 text-blue-600" />
                      正常活跃账号占比（{formatNumber(data.totals.active_users)} / {formatNumber(data.totals.total_users)}）
                    </span>
                    <span className="font-mono font-semibold text-[#0F172A]">{activeUserRate}%</span>
                  </div>
                  <div className="h-2 overflow-hidden rounded-full bg-[#F1F5F9]">
                    <div
                      className="h-full rounded-full bg-blue-600 transition-all"
                      style={{ width: `${activeUserRate}%` }}
                    />
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-2.5 pt-1 sm:grid-cols-3">
                  <div className="flex items-center gap-2.5 rounded-lg border border-[#F1F5F9] bg-[#F8FAFC] px-3 py-2.5">
                    <Mail className="size-4 shrink-0 text-emerald-600" />
                    <div className="min-w-0">
                      <p className="text-[11px] text-[#64748B]">可用发信邮箱</p>
                      <p className="font-mono text-sm font-semibold text-[#0F172A]">
                        {formatNumber(data.totals.enabled_mail_accounts)}
                      </p>
                    </div>
                  </div>
                  <div className="flex items-center gap-2.5 rounded-lg border border-[#F1F5F9] bg-[#F8FAFC] px-3 py-2.5">
                    <Megaphone className="size-4 shrink-0 text-violet-600" />
                    <div className="min-w-0">
                      <p className="text-[11px] text-[#64748B]">生效系统公告</p>
                      <p className="font-mono text-sm font-semibold text-[#0F172A]">
                        {formatNumber(data.totals.published_announcements)}
                      </p>
                    </div>
                  </div>
                  <div className="flex items-center gap-2.5 rounded-lg border border-[#F1F5F9] bg-[#F8FAFC] px-3 py-2.5">
                    <Database className="size-4 shrink-0 text-blue-600" />
                    <div className="min-w-0">
                      <p className="text-[11px] text-[#64748B]">存储架构</p>
                      <p className="truncate text-xs font-semibold text-[#0F172A]">PG 持久 + Redis 实时</p>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>

          {/* 底部逐日明细表 */}
          <div className="rounded-xl border border-[#E2E8F0] bg-white shadow-2xs">
            <div className="flex items-center justify-between border-b border-[#E2E8F0] px-4 py-3 sm:px-5">
              <div className="flex items-center gap-2">
                <Server className="size-4 text-[#64748B]" />
                <h2 className="text-sm font-semibold text-[#0F172A]">逐日运行指标明细（近 {data.days} 天）</h2>
              </div>
              <span className="text-[11px] text-[#94A3B8]">按 UTC 日期聚合</span>
            </div>
            <div className="overflow-x-auto">
              <table className="w-full min-w-[680px] text-left text-xs">
                <thead className="bg-[#F8FAFC] text-[#64748B]">
                  <tr>
                    <th className="px-4 py-2.5 font-medium">日期</th>
                    <th className="px-3 py-2.5 text-right font-medium">日活 DAU</th>
                    <th className="px-3 py-2.5 text-right font-medium">新增用户</th>
                    <th className="px-3 py-2.5 text-right font-medium">对话总量</th>
                    <th className="px-3 py-2.5 text-right font-medium">成功完成</th>
                    <th className="px-3 py-2.5 text-right font-medium">执行失败</th>
                    <th className="px-3 py-2.5 text-right font-medium">文档上传</th>
                    <th className="px-3 py-2.5 text-right font-medium">邮件发信</th>
                    <th className="px-4 py-2.5 text-right font-medium">API 请求</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#F1F5F9]">
                  {[...data.daily_series].reverse().map((row) => (
                    <tr key={row.date} className="hover:bg-[#F8FAFC]">
                      <td className="px-4 py-2 font-mono font-medium text-[#0F172A]">{row.date}</td>
                      <td className="px-3 py-2 text-right font-mono text-[#334155]">{formatNumber(row.active_users)}</td>
                      <td className="px-3 py-2 text-right font-mono text-[#334155]">{formatNumber(row.new_users)}</td>
                      <td className="px-3 py-2 text-right font-mono font-medium text-[#0F172A]">{formatNumber(row.chat_runs)}</td>
                      <td className="px-3 py-2 text-right font-mono text-emerald-600">{formatNumber(row.chat_runs_completed)}</td>
                      <td className="px-3 py-2 text-right font-mono text-red-500">{formatNumber(row.chat_runs_failed)}</td>
                      <td className="px-3 py-2 text-right font-mono text-[#334155]">{formatNumber(row.documents_uploaded)}</td>
                      <td className="px-3 py-2 text-right font-mono text-[#334155]">{formatNumber(row.mail_sent)}</td>
                      <td className="px-4 py-2 text-right font-mono text-[#334155]">{formatNumber(row.api_requests)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
