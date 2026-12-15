// 系统控制台用户管理列表容器：负责数据表格展示与启停开关，编辑/下线/删除弹窗独立位于 UserManagementDialogs.tsx。

import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { LogOut, Pencil, ShieldCheck, Trash2 } from 'lucide-react';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ConsoleUserItem, ConsoleUserStatus } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import {
  useConsoleRoles,
  useConsoleUsers,
  useSetConsoleUserStatus,
} from './api';
import { useActionToast } from './useCrudEditor';
import { UserManagementDialogs, type UserModalState } from './UserManagementDialogs';

const DEFAULT_ROLE_LABELS: Record<string, string> = {
  admin: '管理员',
  user: '普通用户',
};

const STATUS_OPTIONS = [
  { value: 'active', label: '启用' },
  { value: 'disabled', label: '禁用' },
];

const byText = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

function userPrimaryRole(user: ConsoleUserItem): string {
  return user.role || user.roles[0] || 'user';
}

export function UserManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_USERS_WRITE);
  const canAssignRoles = hasPermission(currentUser, PERMISSIONS.CONSOLE_USERS_ASSIGN_ROLES);
  const canReadRoles = hasPermission(currentUser, PERMISSIONS.CONSOLE_ROLES_READ);

  const usersQuery = useConsoleUsers();
  const rolesQuery = useConsoleRoles({ enabled: canReadRoles || canAssignRoles });
  const setStatusMutation = useSetConsoleUserStatus();
  const [modal, setModal] = useState<UserModalState | null>(null);
  const actionToast = useActionToast();

  const handleToggleStatus = useCallback(
    (item: ConsoleUserItem, nextEnabled: boolean) => {
      const nextStatus: ConsoleUserStatus = nextEnabled ? 'active' : 'disabled';
      setStatusMutation.mutate(
        { user_id: item.id, status: nextStatus },
        actionToast.mutationCallbacks({
          successMessage: (updated) =>
            updated.status === 'active'
              ? `已启用用户 ${updated.username}`
              : `已禁用用户 ${updated.username}`,
          errorFallback: '切换用户状态失败',
        }),
      );
    },
    [actionToast, setStatusMutation],
  );

  const roleNameMap = useMemo(() => {
    const map = new Map<string, string>(Object.entries(DEFAULT_ROLE_LABELS));
    for (const role of rolesQuery.data ?? []) {
      map.set(role.code, role.name);
    }
    return map;
  }, [rolesQuery.data]);

  const roleOptions = useMemo(() => {
    const seen = new Map<string, string>();
    for (const role of rolesQuery.data ?? []) {
      seen.set(role.code, role.name);
    }
    for (const user of usersQuery.data ?? []) {
      const code = userPrimaryRole(user);
      if (!seen.has(code)) {
        seen.set(code, roleNameMap.get(code) ?? code);
      }
    }
    return Array.from(seen.entries()).map(([value, label]) => ({ value, label }));
  }, [roleNameMap, rolesQuery.data, usersQuery.data]);

  const filters = useMemo<TableColumnFilter<ConsoleUserItem>[]>(
    () => [
      {
        column: 'role',
        label: '角色',
        options: roleOptions,
        valueOf: (row) => userPrimaryRole(row),
      },
      {
        column: 'status',
        label: '状态',
        options: STATUS_OPTIONS,
        valueOf: (row) => row.status,
      },
    ],
    [roleOptions],
  );

  const columns = useMemo<ColumnDef<ConsoleUserItem, unknown>[]>(() => {
    const cols: ColumnDef<ConsoleUserItem, unknown>[] = [
      {
        id: 'username',
        header: '用户名',
        accessorKey: 'username',
        enableSorting: true,
        sortingFn: (a, b) => byText.compare(a.original.username, b.original.username),
        meta: { widthClass: 'w-[22%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="text-[13px] font-medium text-on-surface">{row.original.username}</span>
        ),
      },
      {
        id: 'email',
        header: '邮箱',
        accessorKey: 'email',
        enableSorting: false,
        meta: { widthClass: 'w-[28%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-on-surface-variant">{row.original.email}</span>
        ),
      },
      {
        id: 'role',
        header: '角色',
        enableSorting: false,
        meta: { widthClass: 'w-[18%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const code = userPrimaryRole(row.original);
          return (
            <span
              className={cn(
                'inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium whitespace-nowrap',
                code === 'admin'
                  ? 'bg-primary/14 text-primary'
                  : 'bg-surface-container text-on-surface-variant',
              )}
            >
              {code === 'admin' && <ShieldCheck aria-hidden="true" className="size-3.5" />}
              {roleNameMap.get(code) ?? code}
            </span>
          );
        },
      },
      {
        id: 'status',
        header: '状态',
        enableSorting: false,
        meta: { widthClass: 'w-[14%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          const isActive = item.status === 'active';
          const isSelf = item.id === currentUser?.id;
          const toggling = setStatusMutation.isPending && setStatusMutation.variables?.user_id === item.id;
          return canWrite ? (
            <div
              className="inline-flex items-center justify-center gap-2"
              title={isSelf ? '不能禁用当前登录账号' : undefined}
            >
              <Switch
                checked={isActive}
                disabled={isSelf || toggling}
                aria-label={`切换用户 ${item.username} 状态`}
                onCheckedChange={(checked) => handleToggleStatus(item, checked)}
              />
              <span className={cn('text-xs font-medium whitespace-nowrap', isActive ? 'text-success' : 'text-error')}>
                {isActive ? '启用' : '禁用'}
              </span>
            </div>
          ) : (
            <span className={cn('inline-flex items-center justify-center gap-1.5 text-xs font-medium whitespace-nowrap', isActive ? 'text-success' : 'text-error')}>
              <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', isActive ? 'bg-success' : 'bg-error')} />
              {isActive ? '启用' : '禁用'}
            </span>
          );
        },
      },
    ];

    if (canWrite) {
      cols.push({
        id: 'actions',
        header: '操作',
        enableSorting: false,
        meta: { widthClass: 'w-[18%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          const isSelf = item.id === currentUser?.id;
          return (
            <div className="flex items-center justify-center gap-1">
              <Button
                variant="ghost"
                size="icon"
                className="size-8"
                aria-label={`编辑用户 ${item.username}`}
                title="编辑用户"
                onClick={() => setModal({ kind: 'edit', user: item })}
              >
                <Pencil aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:text-warning"
                disabled={item.active_sessions === 0}
                aria-label={`强制下线 ${item.username}`}
                title={item.active_sessions === 0 ? '当前无活跃会话' : '强制下线所有会话'}
                onClick={() => setModal({ kind: 'revoke', user: item })}
              >
                <LogOut aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:bg-error-container/60 hover:text-error"
                disabled={isSelf}
                aria-label={`删除用户 ${item.username}`}
                title={isSelf ? '不能删除当前登录账号' : '删除用户'}
                onClick={() => setModal({ kind: 'delete', user: item })}
              >
                <Trash2 aria-hidden="true" className="size-3.5" />
              </Button>
            </div>
          );
        },
      });
    }

    return cols;
  }, [
    canWrite,
    currentUser?.id,
    handleToggleStatus,
    roleNameMap,
    setStatusMutation.isPending,
    setStatusMutation.variables?.user_id,
  ]);

  const getRowId = useCallback((row: ConsoleUserItem) => String(row.id), []);
  const searchText = useCallback((row: ConsoleUserItem) => row.username, []);

  if (usersQuery.isPending) {
    return (
      <div role="status" className="rounded-2xl border border-outline-variant bg-surface-container-lowest px-5 py-10 text-center text-sm text-on-surface-variant dark:bg-surface-container-low">
        正在加载用户列表…
      </div>
    );
  }

  if (usersQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-error/25 bg-error-container px-4 py-3 text-sm text-on-error-container">
        <span>{getErrorMessage(usersQuery.error, '加载用户列表失败')}</span>
        <Button size="sm" variant="outline" onClick={() => void usersQuery.refetch()}>重试</Button>
      </div>
    );
  }

  return (
    <>
      <DataTable
        label="用户"
        data={usersQuery.data ?? []}
        columns={columns}
        getRowId={getRowId}
        filters={filters}
        searchText={searchText}
        searchPlaceholder="搜索用户名"
      />

      <UserManagementDialogs
        modal={modal}
        currentUserId={currentUser?.id}
        canAssignRoles={canAssignRoles}
        roleOptions={roleOptions}
        onClose={() => setModal(null)}
      />
    </>
  );
}
