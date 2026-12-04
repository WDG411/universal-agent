// 发信邮箱池列表容器：负责数据表格展示与启停操作，编辑/测试/删除弹窗独立位于 MailAccountDialogs.tsx。

import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Pencil, Plus, Send, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { MailAccountItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import { formatDateTime } from '@/shared/lib/format';
import { useConsoleMailAccounts, useToggleMailAccount } from './api';
import { MailAccountDialogs, type MailEditorState } from './MailAccountDialogs';

export function MailManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_MAIL_WRITE);

  const listQuery = useConsoleMailAccounts();
  const toggleMutation = useToggleMailAccount();
  const [editor, setEditor] = useState<MailEditorState | null>(null);

  const handleToggle = useCallback(
    (item: MailAccountItem, nextEnabled: boolean) => {
      toggleMutation.mutate(
        { id: item.id, enabled: nextEnabled },
        {
          onSuccess: (updated) => {
            toast.success(updated.enabled ? `已启用发信邮箱「${updated.name}」` : `已停用发信邮箱「${updated.name}」`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '切换发信邮箱状态失败');
          },
        },
      );
    },
    [toggleMutation],
  );

  const filters = useMemo<TableColumnFilter<MailAccountItem>[]>(
    () => [
      {
        column: 'enabled',
        label: '状态',
        options: [
          { value: 'enabled', label: '已启用' },
          { value: 'disabled', label: '已停用' },
        ],
        valueOf: (row) => (row.enabled ? 'enabled' : 'disabled'),
      },
    ],
    [],
  );

  const columns = useMemo<ColumnDef<MailAccountItem, unknown>[]>(() => {
    const cols: ColumnDef<MailAccountItem, unknown>[] = [
      {
        id: 'name',
        header: '发信账号',
        enableSorting: false,
        meta: { widthClass: 'w-[24%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <div className="inline-flex flex-col items-center gap-0.5">
            <span className="text-[13px] font-medium text-[#0F172A]">{row.original.name}</span>
            <span className="font-mono text-[11px] text-[#64748B]">{row.original.from_email}</span>
          </div>
        ),
      },
      {
        id: 'smtp',
        header: 'SMTP 服务器',
        enableSorting: false,
        meta: { widthClass: 'w-[24%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <div className="inline-flex items-center justify-center gap-1.5">
            <span className="font-mono text-xs text-[#334155]">
              {row.original.smtp_host}:{row.original.smtp_port}
            </span>
            {row.original.use_tls && (
              <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10px] font-medium text-[#1D4ED8]">
                TLS
              </span>
            )}
          </div>
        ),
      },
      {
        id: 'priority',
        header: '优先级',
        accessorKey: 'priority',
        enableSorting: true,
        meta: { widthClass: 'w-[10%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#475569]">{row.original.priority}</span>
        ),
      },
      {
        id: 'enabled',
        header: '状态',
        enableSorting: false,
        meta: { widthClass: 'w-[14%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          const toggling = toggleMutation.isPending && toggleMutation.variables?.id === item.id;
          return canWrite ? (
            <div className="inline-flex items-center justify-center gap-2">
              <Switch
                checked={item.enabled}
                disabled={toggling}
                aria-label={`切换发信邮箱 ${item.name} 状态`}
                onCheckedChange={(checked) => handleToggle(item, checked)}
              />
              <span className={cn('text-xs font-medium', item.enabled ? 'text-[#0F766E]' : 'text-[#64748B]')}>
                {item.enabled ? '启用' : '停用'}
              </span>
            </div>
          ) : (
            <span className={cn('inline-flex items-center gap-1.5 text-xs font-medium', item.enabled ? 'text-[#0F766E]' : 'text-[#64748B]')}>
              <span aria-hidden="true" className={cn('size-1.5 rounded-full', item.enabled ? 'bg-[#059669]' : 'bg-slate-400')} />
              {item.enabled ? '启用' : '停用'}
            </span>
          );
        },
      },
      {
        id: 'health',
        header: '最近状态',
        enableSorting: false,
        meta: { widthClass: 'w-[16%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          if (item.last_error) {
            return (
              <span
                className="mx-auto block max-w-[150px] truncate rounded-full bg-[#FEF2F2] px-2 py-0.5 text-[11px] font-medium text-[#B91C1C]"
                title={item.last_error}
              >
                失败：{item.last_error}
              </span>
            );
          }
          if (item.last_used_at) {
            return (
              <span className="font-mono text-[11px] text-[#0F766E]">
                正常 · {formatDateTime(item.last_used_at)}
              </span>
            );
          }
          return <span className="text-xs text-[#94A3B8]">尚未使用</span>;
        },
      },
    ];

    if (canWrite) {
      cols.push({
        id: 'actions',
        header: '操作',
        enableSorting: false,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="flex items-center justify-center gap-1">
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:text-[#1D4ED8]"
                aria-label={`测试发信 ${item.name}`}
                title="发送测试邮件"
                onClick={() => setEditor({ kind: 'test', item })}
              >
                <Send aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8"
                aria-label={`编辑发信邮箱 ${item.name}`}
                title="编辑配置"
                onClick={() => setEditor({ kind: 'edit', item })}
              >
                <Pencil aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:text-[#DC2626]"
                aria-label={`删除发信邮箱 ${item.name}`}
                title="删除"
                onClick={() => setEditor({ kind: 'delete', item })}
              >
                <Trash2 aria-hidden="true" className="size-3.5" />
              </Button>
            </div>
          );
        },
      });
    }

    return cols;
  }, [canWrite, handleToggle, toggleMutation.isPending, toggleMutation.variables?.id]);

  const getRowId = useCallback((row: MailAccountItem) => row.id, []);
  const searchText = useCallback(
    (row: MailAccountItem) => `${row.name} ${row.from_email} ${row.smtp_host} ${row.username}`,
    [],
  );

  if (listQuery.isPending) {
    return (
      <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
        正在加载发信邮箱池…
      </div>
    );
  }

  if (listQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{listQuery.error instanceof ApiError ? listQuery.error.message : '加载发信邮箱池失败'}</span>
        <Button size="sm" variant="outline" onClick={() => void listQuery.refetch()}>重试</Button>
      </div>
    );
  }

  const dialogKey = editor ? `${editor.kind}-${'item' in editor ? editor.item.id : 'new'}` : 'closed';

  return (
    <>
      <DataTable
        label="发信邮箱"
        data={listQuery.data ?? []}
        columns={columns}
        getRowId={getRowId}
        filters={filters}
        searchText={searchText}
        searchPlaceholder="搜索名称、发件邮箱或 SMTP 主机"
        action={
          canWrite ? (
            <Button size="sm" onClick={() => setEditor({ kind: 'create' })}>
              <Plus aria-hidden="true" className="size-3.5" />
              新增发信邮箱
            </Button>
          ) : undefined
        }
      />

      <MailAccountDialogs
        key={dialogKey}
        editor={editor}
        defaultTestEmail={currentUser?.email ?? ''}
        onClose={() => setEditor(null)}
      />
    </>
  );
}
