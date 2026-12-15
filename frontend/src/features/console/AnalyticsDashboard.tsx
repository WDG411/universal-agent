// 系统控制台数据大屏：顶部采用「数据概览 / 运行明细」Tab 切换，
// 概览页基于 Recharts 呈现核心 KPI、组合趋势、执行分布、RAG 流水线、模型资产与活跃用户榜；
// 明细页复用系统统一 DataTable 组件提供排序、搜索与分页。

import { useMemo, useState } from 'react';
import { BarChart3, RefreshCw, TableProperties } from 'lucide-react';
import { cn } from '@/shared/lib/cn';
import { formatTime } from '@/shared/lib/format';
import {
  type AnalyticsRangeDays,
  type DailyMetricPoint,
  useConsoleAnalytics,
  useForceRefreshAnalytics,
} from './analyticsApi';
import { AnalyticsDailyTable } from './analytics/AnalyticsDailyTable';
import { computeDeltaPercent } from './analytics/analyticsFormat';
import { AnalyticsKpiRow } from './analytics/AnalyticsKpiRow';
import { AnalyticsOverviewCharts } from './analytics/AnalyticsOverviewCharts';

type DashboardTab = 'overview' | 'details';

const RANGE_OPTIONS: readonly { value: AnalyticsRangeDays; label: string }[] = [
  { value: 7, label: '近 7 天' },
  { value: 14, label: '近 14 天' },
  { value: 30, label: '近 30 天' },
];

export function AnalyticsDashboard() {
  const [activeTab, setActiveTab] = useState<DashboardTab>('overview');
  const [days, setDays] = useState<AnalyticsRangeDays>(14);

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

  return (
    <div className="space-y-5">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div
          role="tablist"
          aria-label="数据大屏视图切换"
          className="inline-flex w-fit items-center gap-1 rounded-full border border-outline-variant/60 bg-surface-container p-1"
        >
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'overview'}
            onClick={() => setActiveTab('overview')}
            className={cn(
              'inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition-all',
              activeTab === 'overview'
                ? 'bg-surface-container-lowest text-primary shadow-subtle dark:bg-surface-container-high'
                : 'text-on-surface-variant hover:text-on-surface',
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
              'inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition-all',
              activeTab === 'details'
                ? 'bg-surface-container-lowest text-primary shadow-subtle dark:bg-surface-container-high'
                : 'text-on-surface-variant hover:text-on-surface',
            )}
          >
            <TableProperties className="size-3.5" />
            运行明细
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-full border border-outline-variant/60 bg-surface-container p-1">
            {RANGE_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                onClick={() => setDays(opt.value)}
                className={cn(
                  'cursor-pointer rounded-full px-3 py-1 text-xs font-medium transition-all',
                  days === opt.value
                    ? 'bg-surface-container-lowest text-primary shadow-subtle dark:bg-surface-container-high'
                    : 'text-on-surface-variant hover:text-on-surface',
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
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-outline-variant bg-surface-container-lowest px-3.5 py-1.5 text-xs font-medium text-on-surface shadow-subtle transition-colors hover:bg-surface-container disabled:opacity-50 dark:bg-surface-container-low"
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
              <div key={i} className="h-36 animate-pulse rounded-2xl border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low" />
            ))}
          </div>
          <div className="h-80 animate-pulse rounded-2xl border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low" />
        </div>
      ) : isError || !data ? (
        <div className="rounded-2xl border border-error/25 bg-error-container p-6 text-center text-sm text-on-error-container">
          数据大屏加载失败，请确认后端服务与数据库连接正常后重试
        </div>
      ) : activeTab === 'details' ? (
        <AnalyticsDailyTable rows={detailRows} />
      ) : (
        <>
          <AnalyticsKpiRow
            data={data}
            series={seriesWithShortDate}
            periodStats={periodStats}
            successRateNum={successRateNum}
            docReadyRate={docReadyRate}
          />
          <AnalyticsOverviewCharts
            data={data}
            series={seriesWithShortDate}
            successRateNum={successRateNum}
          />
        </>
      )}
    </div>
  );
}
