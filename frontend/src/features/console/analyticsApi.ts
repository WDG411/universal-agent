// 控制台数据大屏查询接口与类型定义。

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { httpGet } from '@/shared/api/http';

export type AnalyticsRangeDays = 7 | 14 | 30;

export interface AnalyticsRealtimeSummary {
  online_users_5m: number;
  today_dau: number;
  today_chat_runs: number;
  today_api_requests: number;
  active_sessions: number;
  redis_connected: boolean;
}

export interface AnalyticsTotalsSummary {
  total_users: number;
  active_users: number;
  total_threads: number;
  total_runs: number;
  total_knowledge_bases: number;
  total_documents: number;
  ready_documents: number;
  enabled_mail_accounts: number;
  published_announcements: number;
}

export interface RunStatusBreakdown {
  completed: number;
  interrupted: number;
  cancelled: number;
  error: number;
  running: number;
}

export interface DailyMetricPoint {
  date: string;
  active_users: number;
  new_users: number;
  chat_runs: number;
  chat_runs_completed: number;
  chat_runs_failed: number;
  documents_uploaded: number;
  mail_sent: number;
  mail_failed: number;
  api_requests: number;
}

export interface AnalyticsOverviewResponse {
  days: number;
  generated_at: string;
  realtime: AnalyticsRealtimeSummary;
  totals: AnalyticsTotalsSummary;
  run_status_breakdown: RunStatusBreakdown;
  daily_series: DailyMetricPoint[];
}

export const analyticsQueryKeys = {
  overview: (days: AnalyticsRangeDays) => ['console', 'analytics', 'overview', days] as const,
};

export function useConsoleAnalytics(days: AnalyticsRangeDays) {
  return useQuery({
    queryKey: analyticsQueryKeys.overview(days),
    queryFn: () => httpGet<AnalyticsOverviewResponse>(`/console/analytics/overview?days=${days}`),
    refetchInterval: 30_000,
  });
}

export function useForceRefreshAnalytics(days: AnalyticsRangeDays) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () =>
      httpGet<AnalyticsOverviewResponse>(`/console/analytics/overview?days=${days}&force_refresh=true`),
    onSuccess: (fresh) => {
      queryClient.setQueryData(analyticsQueryKeys.overview(days), fresh);
    },
  });
}
