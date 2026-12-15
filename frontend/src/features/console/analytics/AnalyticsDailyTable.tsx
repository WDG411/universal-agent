// 数据大屏「运行明细」Tab：复用全站统一 DataTable 展示逐日指标。

import { useCallback, useMemo } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { cn } from '@/shared/lib/cn';
import { formatNumber } from '@/shared/lib/format';
import type { DailyMetricPoint } from '../analyticsApi';

interface AnalyticsDailyTableProps {
  rows: DailyMetricPoint[];
}

export function AnalyticsDailyTable({ rows }: AnalyticsDailyTableProps) {
  const columns = useMemo<ColumnDef<DailyMetricPoint, unknown>[]>(
    () => [
      {
        id: 'date',
        header: '日期',
        accessorKey: 'date',
        enableSorting: true,
        meta: { widthClass: 'w-[14%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs font-medium tabular-nums text-on-surface">{row.original.date}</span>
        ),
      },
      {
        id: 'active_users',
        header: '日活 DAU',
        accessorKey: 'active_users',
        enableSorting: true,
        meta: { widthClass: 'w-[10%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs tabular-nums text-on-surface-variant">{formatNumber(row.original.active_users)}</span>
        ),
      },
      {
        id: 'new_users',
        header: '新增用户',
        accessorKey: 'new_users',
        enableSorting: true,
        meta: { widthClass: 'w-[10%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs tabular-nums text-on-surface-variant">{formatNumber(row.original.new_users)}</span>
        ),
      },
      {
        id: 'chat_runs',
        header: '对话总量',
        accessorKey: 'chat_runs',
        enableSorting: true,
        meta: { widthClass: 'w-[11%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs font-semibold tabular-nums text-on-surface">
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
          if (finished === 0) return <span className="font-mono text-xs text-on-surface-variant/60">—</span>;
          const rate = Math.round((row.original.chat_runs_completed / finished) * 100);
          return (
            <span
              className={cn(
                'inline-block rounded-full px-2 py-0.5 font-mono text-[11px] font-medium tabular-nums',
                rate >= 95
                  ? 'bg-success/14 text-success'
                  : rate >= 80
                    ? 'bg-warning/15 text-warning'
                    : 'bg-error-container text-on-error-container',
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
              'font-mono text-xs tabular-nums',
              row.original.chat_runs_failed > 0 ? 'font-medium text-error' : 'text-on-surface-variant/60',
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
          <span className="font-mono text-xs tabular-nums text-on-surface-variant">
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
          <span className="font-mono text-xs tabular-nums text-on-surface-variant">{formatNumber(row.original.mail_sent)}</span>
        ),
      },
      {
        id: 'api_requests',
        header: 'API 请求',
        accessorKey: 'api_requests',
        enableSorting: true,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs tabular-nums text-on-surface-variant">{formatNumber(row.original.api_requests)}</span>
        ),
      },
    ],
    [],
  );

  const getRowId = useCallback((row: DailyMetricPoint) => row.date, []);

  return (
    <DataTable
      label="逐日运行明细"
      data={rows}
      columns={columns}
      getRowId={getRowId}
      minTableWidthClass="min-w-[780px]"
    />
  );
}
