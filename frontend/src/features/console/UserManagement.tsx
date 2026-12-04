import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Lock, LogOut, Shield, ShieldCheck, UserCheck, UserX } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ConsoleUserItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { cn } from '@/shared/lib/cn';
import {
  useConsoleRoles,
  useConsoleUsers,
  useRevokeConsoleUserSessions,
  useSetConsoleUserRoles,
  useSetConsoleUserStatus,
} from './api';

type PendingAction =
  | { kind: 'status'; user: ConsoleUserItem; nextStatus: 'active' | 'disabled' }
  | { kind: 'revoke'; user: ConsoleUserItem }
  | { kind: 'roles'; user: ConsoleUserItem };

const DEFAULT_ROLE_LABELS: Record<string, string> = {
  admin: '管理员',
  user: '普通用户',
};

const USER_STATUSES = {
  active: { label: '正常', dot: 'bg-[#059669]', text: 'text-[#0F766E]' },
  disabled: { label: '已禁用', dot: 'bg-[#DC2626]', text: 'text-[#B91C1C]' },
} as const;

const byText = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

function formatDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function UserManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_USERS_WRITE);
  const canAssignRoles = hasPermission(currentUser, PERMISSIONS.CONSOLE_USERS_ASSIGN_ROLES);
  const canReadRoles = hasPermission(currentUser, PERMISSIONS.CONSOLE_ROLES_READ);

  const usersQuery = useConsoleUsers();
  const rolesQuery = useConsoleRoles({ enabled: canReadRoles || canAssignRoles });
  const setStatusMutation = useSetConsoleUserStatus();
  const revokeMutation = useRevokeConsoleUserSessions();
  const setRolesMutation = useSetConsoleUserRoles();

  const [pendingAction, setPendingAction] = useState<PendingAction | null>(null);
  const [draftRoles, setDraftRoles] = useState<string[]>([]);

  const roleNameMap = useMemo(() => {
    const map = new Map<string, string>(Object.entries(DEFAULT_ROLE_LABELS));
    for (const role of rolesQuery.data ?? []) {
      map.set(role.code, role.name);
    }
    return map;
  }, [rolesQuery.data]);

  const roleFilterOptions = useMemo(() => {
    const seen = new Map<string, string>();
    for (const role of rolesQuery.data ?? []) {
      seen.set(role.code, role.name);
    }
    for (const user of usersQuery.data ?? []) {
      for (const code of user.roles) {
        if (!seen.has(code)) {
          seen.set(code, roleNameMap.get(code) ?? code);
        }
      }
    }
    return Array.from(seen.entries()).map(([value, label]) => ({ value, label }));
  }, [roleNameMap, rolesQuery.data, usersQuery.data]);

  const filters = useMemo<TableColumnFilter<ConsoleUserItem>[]>(
    () => [
      {
        column: 'roles',
        label: '角色',
        options: roleFilterOptions,
        valuesOf: (row) => row.roles,
      },
      {
        column: 'status',
        label: '状态',
        options: [
          { value: 'active', label: '正常' },
          { value: 'disabled', label: '已禁用' },
        ],
        valueOf: (row) => row.status,
      },
    ],
    [roleFilterOptions],
  );

  const openRoleDialog = useCallback((user: ConsoleUserItem) => {
    setDraftRoles(user.roles);
    setPendingAction({ kind: 'roles', user });
  }, []);

  const showActions = canWrite || canAssignRoles;

  const columns = useMemo<ColumnDef<ConsoleUserItem, unknown>[]>(() => {
    const cols: ColumnDef<ConsoleUserItem, unknown>[] = [
      {
        id: 'username',
        header: '用户名',
        accessorKey: 'username',
        enableSorting: true,
        sortingFn: (a, b) => byText.compare(a.original.username, b.original.username),
        meta: { widthClass: 'w-[20%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const isSelf = row.original.id === currentUser?.id;
          return (
            <div className="inline-flex items-center justify-center gap-1.5">
              <span className="text-[13px] font-medium text-[#0F172A]">{row.original.username}</span>
              {isSelf && (
                <span className="rounded-full bg-[#DBEAFE] px-1.5 py-0.5 text-[10px] font-medium text-[#1D4ED8]">
                  当前
                </span>
              )}
            </div>
          );
        },
      },
      {
        id: 'roles',
        header: '角色',
        enableSorting: false,
        meta: { widthClass: 'w-[24%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <div className="flex flex-wrap items-center justify-center gap-1">
            {row.original.roles.map((code) => (
              <span
                key={code}
                className={cn(
                  'inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium whitespace-nowrap',
                  code === 'admin'
                    ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                    : 'bg-[#F1F5F9] text-[#475569]',
                )}
              >
                {code === 'admin' && <ShieldCheck aria-hidden="true" className="size-3" />}
                {roleNameMap.get(code) ?? code}
              </span>
            ))}
          </div>
        ),
      },
      {
        id: 'status',
        header: '状态',
        enableSorting: false,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const meta = USER_STATUSES[row.original.status];
          return (
            <span className={cn('inline-flex items-center justify-center gap-1.5 text-xs font-medium whitespace-nowrap', meta.text)}>
              <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', meta.dot)} />
              {meta.label}
            </span>
          );
        },
      },
      {
        id: 'active_sessions',
        header: '活跃会话',
        accessorKey: 'active_sessions',
        enableSorting: true,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#475569]">{row.original.active_sessions}</span>
        ),
      },
      {
        id: 'created_at',
        header: '注册时间',
        accessorKey: 'created_at',
        enableSorting: true,
        meta: { widthClass: 'w-[16%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs whitespace-nowrap text-[#64748B]">
            {formatDate(row.original.created_at)}
          </span>
        ),
      },
    ];

    if (showActions) {
      cols.push({
        id: 'actions',
        header: '操作',
        enableSorting: false,
        meta: { widthClass: 'w-[16%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          const isSelf = item.id === currentUser?.id;
          return (
            <div className="flex items-center justify-center gap-1">
              {canAssignRoles && (
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-8"
                  aria-label={`分配角色 ${item.username}`}
                  title="分配角色"
                  onClick={() => openRoleDialog(item)}
                >
                  <Shield aria-hidden="true" className="size-3.5" />
                </Button>
              )}
              {canWrite && (
                <>
                  <Button
                    variant="ghost"
                    size="icon"
                    className={cn(
                      'size-8',
                      item.status === 'active'
                        ? 'hover:text-[#DC2626]'
                        : 'hover:text-[#059669]',
                    )}
                    disabled={isSelf && item.status === 'active'}
                    aria-label={item.status === 'active' ? `禁用 ${item.username}` : `启用 ${item.username}`}
                    title={
                      isSelf && item.status === 'active'
                        ? '不能禁用当前登录账号'
                        : item.status === 'active'
                          ? '禁用账号'
                          : '启用账号'
                    }
                    onClick={() =>
                      setPendingAction({
                        kind: 'status',
                        user: item,
                        nextStatus: item.status === 'active' ? 'disabled' : 'active',
                      })
                    }
                  >
                    {item.status === 'active' ? (
                      <UserX aria-hidden="true" className="size-3.5" />
                    ) : (
                      <UserCheck aria-hidden="true" className="size-3.5" />
                    )}
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="size-8 hover:text-[#B45309]"
                    disabled={item.active_sessions === 0}
                    aria-label={`强制下线 ${item.username}`}
                    title={item.active_sessions === 0 ? '当前无活跃会话' : '强制下线所有会话'}
                    onClick={() => setPendingAction({ kind: 'revoke', user: item })}
                  >
                    <LogOut aria-hidden="true" className="size-3.5" />
                  </Button>
                </>
              )}
            </div>
          );
        },
      });
    }

    return cols;
  }, [canAssignRoles, canWrite, currentUser?.id, openRoleDialog, roleNameMap, showActions]);

  const actionBusy =
    setStatusMutation.isPending || revokeMutation.isPending || setRolesMutation.isPending;

  function confirmAction() {
    if (!pendingAction) return;
    if (pendingAction.kind === 'status') {
      const { user, nextStatus } = pendingAction;
      setStatusMutation.mutate(
        { user_id: user.id, status: nextStatus },
        {
          onSuccess: () => {
            setPendingAction(null);
            toast.success(nextStatus === 'disabled' ? `已禁用账号 ${user.username}` : `已启用账号 ${user.username}`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '更新账号状态失败');
          },
        },
      );
      return;
    }

    if (pendingAction.kind === 'revoke') {
      const { user } = pendingAction;
      revokeMutation.mutate(
        { user_id: user.id },
        {
          onSuccess: ({ revoked_sessions }) => {
            setPendingAction(null);
            toast.success(
              revoked_sessions > 0
                ? `已强制下线 ${user.username}（撤销 ${revoked_sessions} 个会话）`
                : `${user.username} 当前无活跃会话`,
            );
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '强制下线失败');
          },
        },
      );
      return;
    }

    const { user } = pendingAction;
    if (draftRoles.length === 0) {
      toast.error('请至少保留一个角色');
      return;
    }
    setRolesMutation.mutate(
      { user_id: user.id, role_codes: draftRoles },
      {
        onSuccess: () => {
          setPendingAction(null);
          toast.success(`已更新 ${user.username} 的角色`);
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '分配角色失败');
        },
      },
    );
  }

  const getRowId = useCallback((row: ConsoleUserItem) => String(row.id), []);
  const searchText = useCallback(
    (row: ConsoleUserItem) => `${row.username} ${row.roles.map((r) => roleNameMap.get(r) ?? r).join(' ')}`,
    [roleNameMap],
  );

  if (usersQuery.isPending) {
    return (
      <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
        正在加载用户列表…
      </div>
    );
  }

  if (usersQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{usersQuery.error instanceof ApiError ? usersQuery.error.message : '加载用户列表失败'}</span>
        <Button size="sm" variant="outline" onClick={() => void usersQuery.refetch()}>重试</Button>
      </div>
    );
  }

  const availableRoles = rolesQuery.data ?? [];

  return (
    <>
      <DataTable
        label="用户"
        data={usersQuery.data ?? []}
        columns={columns}
        getRowId={getRowId}
        filters={filters}
        searchText={searchText}
        searchPlaceholder="搜索用户名或角色"
      />

      <DialogRoot open={Boolean(pendingAction)} onOpenChange={(open) => !open && !actionBusy && setPendingAction(null)}>
        {pendingAction?.kind === 'roles' ? (
          <DialogContent
            title={`分配角色 · ${pendingAction.user.username}`}
            description="角色变更立即生效，用户下次请求将按新权限校验。"
            className="max-w-md"
          >
            <div className="space-y-4">
              {rolesQuery.isPending ? (
                <p className="py-6 text-center text-xs text-[#64748B]">正在加载角色列表…</p>
              ) : (
                <div className="max-h-72 space-y-2 overflow-y-auto pr-1">
                  {availableRoles.map((role) => {
                    const checked = draftRoles.includes(role.code);
                    const lockedSelfAdmin =
                      pendingAction.user.id === currentUser?.id && role.code === 'admin' && checked;
                    return (
                      <label
                        key={role.code}
                        className={cn(
                          'flex items-start gap-3 rounded-lg border px-3 py-2.5 transition-colors',
                          checked
                            ? 'border-[#BFDBFE] bg-[#EFF6FF]/60'
                            : 'border-[#E2E8F0] bg-white hover:bg-[#F8FAFC]',
                          lockedSelfAdmin ? 'cursor-not-allowed opacity-80' : 'cursor-pointer',
                        )}
                      >
                        <input
                          type="checkbox"
                          className="mt-0.5 size-3.5 accent-[#1D4ED8]"
                          checked={checked}
                          disabled={lockedSelfAdmin}
                          onChange={(event) => {
                            const nextChecked = event.target.checked;
                            setDraftRoles((prev) =>
                              nextChecked ? [...prev, role.code] : prev.filter((c) => c !== role.code),
                            );
                          }}
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-[13px] font-medium text-[#0F172A]">{role.name}</span>
                            <span className="font-mono text-[11px] text-[#64748B]">{role.code}</span>
                            {role.is_system && (
                              <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 text-[10px] font-medium text-[#475569]">
                                内置
                              </span>
                            )}
                            {lockedSelfAdmin && (
                              <span className="inline-flex items-center gap-0.5 text-[10px] text-[#1D4ED8]">
                                <Lock aria-hidden="true" className="size-2.5" />
                                当前账号不可移除
                              </span>
                            )}
                          </div>
                          {role.description && (
                            <p className="mt-0.5 text-xs text-[#64748B]">{role.description}</p>
                          )}
                        </div>
                      </label>
                    );
                  })}
                </div>
              )}

              <div className="flex justify-end gap-2 pt-2">
                <Button variant="ghost" disabled={actionBusy} onClick={() => setPendingAction(null)}>
                  取消
                </Button>
                <Button disabled={actionBusy || draftRoles.length === 0} onClick={confirmAction}>
                  {actionBusy ? '保存中…' : '保存角色'}
                </Button>
              </div>
            </div>
          </DialogContent>
        ) : pendingAction ? (
          <DialogContent
            title={
              pendingAction.kind === 'revoke'
                ? `强制下线 ${pendingAction.user.username}？`
                : pendingAction.nextStatus === 'disabled'
                  ? `禁用账号 ${pendingAction.user.username}？`
                  : `启用账号 ${pendingAction.user.username}？`
            }
            description={
              pendingAction.kind === 'revoke'
                ? '将立即撤销该用户全部活跃登录会话，已打开的对话流也会中断。'
                : pendingAction.nextStatus === 'disabled'
                  ? '禁用后将立即撤销该用户所有在线会话，并阻止其再次登录。'
                  : '启用后该用户可重新登录并使用工作台。'
            }
            className="max-w-md"
          >
            <div className="flex justify-end gap-2 pt-2">
              <Button variant="ghost" disabled={actionBusy} onClick={() => setPendingAction(null)}>
                取消
              </Button>
              <Button
                variant={
                  pendingAction.kind === 'revoke' || pendingAction.nextStatus === 'disabled'
                    ? 'danger'
                    : 'primary'
                }
                disabled={actionBusy}
                onClick={confirmAction}
              >
                {actionBusy ? '处理中…' : '确认'}
              </Button>
            </div>
          </DialogContent>
        ) : null}
      </DialogRoot>
    </>
  );
}
