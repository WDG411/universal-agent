// 系统控制台用户管理列表：支持编辑资料/密码回显与重置/角色/状态开关、强制下线活跃会话与永久删除用户。

import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Eye, EyeOff, Lock, LogOut, Pencil, ShieldCheck, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ConsoleUserItem, ConsoleUserStatus } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Select } from '@/shared/components/ui/Select';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import {
  useConsoleRoles,
  useConsoleUsers,
  useDeleteConsoleUser,
  useRevokeConsoleUserSessions,
  useSetConsoleUserStatus,
  useUpdateConsoleUser,
} from './api';

type ModalState =
  | { kind: 'edit'; user: ConsoleUserItem }
  | { kind: 'revoke'; user: ConsoleUserItem }
  | { kind: 'delete'; user: ConsoleUserItem };

type EditFieldErrors = Partial<Record<'username' | 'email' | 'password', string>>;

const EMAIL_RE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;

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
  const updateUserMutation = useUpdateConsoleUser();
  const setStatusMutation = useSetConsoleUserStatus();
  const revokeMutation = useRevokeConsoleUserSessions();
  const deleteMutation = useDeleteConsoleUser();

  const [modal, setModal] = useState<ModalState | null>(null);
  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [roleCode, setRoleCode] = useState('user');
  const [status, setStatus] = useState<ConsoleUserStatus>('active');
  const [fieldErrors, setFieldErrors] = useState<EditFieldErrors>({});

  const handleToggleStatus = useCallback(
    (item: ConsoleUserItem, nextEnabled: boolean) => {
      const nextStatus: ConsoleUserStatus = nextEnabled ? 'active' : 'disabled';
      setStatusMutation.mutate(
        { user_id: item.id, status: nextStatus },
        {
          onSuccess: (updated) => {
            toast.success(
              updated.status === 'active'
                ? `已启用用户 ${updated.username}`
                : `已禁用用户 ${updated.username}`,
            );
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '切换用户状态失败');
          },
        },
      );
    },
    [setStatusMutation],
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

  const openEditModal = useCallback((user: ConsoleUserItem) => {
    setUsername(user.username);
    setEmail(user.email);
    setPassword(user.password ?? '');
    setShowPassword(false);
    setRoleCode(userPrimaryRole(user));
    setStatus(user.status);
    setFieldErrors({});
    setModal({ kind: 'edit', user });
  }, []);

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
          <span className="text-[13px] font-medium text-[#0F172A]">{row.original.username}</span>
        ),
      },
      {
        id: 'email',
        header: '邮箱',
        accessorKey: 'email',
        enableSorting: false,
        meta: { widthClass: 'w-[28%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#475569]">{row.original.email}</span>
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
                  ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                  : 'bg-[#F1F5F9] text-[#475569]',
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
              <span className={cn('text-xs font-medium whitespace-nowrap', isActive ? 'text-[#0F766E]' : 'text-[#B91C1C]')}>
                {isActive ? '启用' : '禁用'}
              </span>
            </div>
          ) : (
            <span className={cn('inline-flex items-center justify-center gap-1.5 text-xs font-medium whitespace-nowrap', isActive ? 'text-[#0F766E]' : 'text-[#B91C1C]')}>
              <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', isActive ? 'bg-[#059669]' : 'bg-[#DC2626]')} />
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
                onClick={() => openEditModal(item)}
              >
                <Pencil aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:text-[#B45309]"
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
                className="size-8 hover:bg-red-50 hover:text-[#DC2626]"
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
    openEditModal,
    roleNameMap,
    setStatusMutation.isPending,
    setStatusMutation.variables?.user_id,
  ]);

  const busy = updateUserMutation.isPending || revokeMutation.isPending || deleteMutation.isPending;

  function handleEditSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (modal?.kind !== 'edit') return;

    const trimmedName = username.trim();
    const trimmedEmail = email.trim().toLowerCase();
    const initialPassword = modal.user.password ?? '';
    const passwordChanged = password !== initialPassword;
    const nextErrors: EditFieldErrors = {};

    if (trimmedName.length < 2) {
      nextErrors.username = '用户名长度不能少于 2 个字符';
    }
    if (!EMAIL_RE.test(trimmedEmail)) {
      nextErrors.email = '请输入正确的邮箱地址';
    }
    if (passwordChanged && password && password.length < 6) {
      nextErrors.password = '密码长度不能少于 6 位';
    }

    if (Object.keys(nextErrors).length > 0) {
      setFieldErrors(nextErrors);
      return;
    }

    setFieldErrors({});
    updateUserMutation.mutate(
      {
        user_id: modal.user.id,
        username: trimmedName,
        email: trimmedEmail,
        role_code: roleCode,
        status,
        password: passwordChanged && password ? password : null,
      },
      {
        onSuccess: () => {
          setModal(null);
          toast.success(`已保存用户 ${trimmedName} 的信息`);
        },
        onError: (err) => {
          if (err instanceof ApiError) {
            if (err.code === 'USERNAME_TAKEN' || err.code === 'INVALID_USERNAME') {
              setFieldErrors({ username: err.message });
              return;
            }
            if (err.code === 'EMAIL_TAKEN') {
              setFieldErrors({ email: err.message });
              return;
            }
            toast.error(err.message);
            return;
          }
          toast.error('保存用户信息失败');
        },
      },
    );
  }

  function handleConfirmRevoke() {
    if (modal?.kind !== 'revoke') return;
    const { user } = modal;
    revokeMutation.mutate(
      { user_id: user.id },
      {
        onSuccess: ({ revoked_sessions }) => {
          setModal(null);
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
  }

  function handleConfirmDelete() {
    if (modal?.kind !== 'delete') return;
    const { user } = modal;
    deleteMutation.mutate(
      { user_id: user.id },
      {
        onSuccess: () => {
          setModal(null);
          toast.success(`已永久删除用户 ${user.username}`);
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '删除用户失败');
        },
      },
    );
  }

  const getRowId = useCallback((row: ConsoleUserItem) => String(row.id), []);
  const searchText = useCallback((row: ConsoleUserItem) => row.username, []);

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

  const editingSelf = modal?.kind === 'edit' && modal.user.id === currentUser?.id;
  const selfAdminLocked = editingSelf && userPrimaryRole(modal.user) === 'admin';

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

      <DialogRoot open={Boolean(modal)} onOpenChange={(open) => !open && !busy && setModal(null)}>
        {modal?.kind === 'edit' ? (
          <DialogContent
            title={`编辑用户 · ${modal.user.username}`}
            description="修改后立即生效；若将状态改为禁用，会自动撤销该用户的在线会话"
            className="max-w-md"
          >
            <form noValidate className="space-y-4" onSubmit={handleEditSubmit}>
              <div className="space-y-1.5">
                <label htmlFor="edit-user-username" className="text-xs font-medium text-[#334155]">
                  用户名
                </label>
                <Input
                  id="edit-user-username"
                  value={username}
                  aria-invalid={Boolean(fieldErrors.username)}
                  onChange={(e) => {
                    setUsername(e.target.value);
                    if (fieldErrors.username) {
                      setFieldErrors((prev) => ({ ...prev, username: undefined }));
                    }
                  }}
                  maxLength={80}
                  className={cn(fieldErrors.username && 'border-[#DC2626] focus:border-[#DC2626]')}
                />
                {fieldErrors.username && (
                  <p role="alert" className="text-xs text-[#DC2626]">{fieldErrors.username}</p>
                )}
              </div>

              <div className="space-y-1.5">
                <label htmlFor="edit-user-email" className="text-xs font-medium text-[#334155]">
                  邮箱
                </label>
                <Input
                  id="edit-user-email"
                  type="email"
                  value={email}
                  aria-invalid={Boolean(fieldErrors.email)}
                  onChange={(e) => {
                    setEmail(e.target.value);
                    if (fieldErrors.email) {
                      setFieldErrors((prev) => ({ ...prev, email: undefined }));
                    }
                  }}
                  maxLength={255}
                  className={cn(fieldErrors.email && 'border-[#DC2626] focus:border-[#DC2626]')}
                />
                {fieldErrors.email && (
                  <p role="alert" className="text-xs text-[#DC2626]">{fieldErrors.email}</p>
                )}
              </div>

              <div className="space-y-1.5">
                <label htmlFor="edit-user-password" className="text-xs font-medium text-[#334155]">
                  登录密码
                </label>
                <div className="relative flex items-center">
                  <Input
                    id="edit-user-password"
                    type={showPassword ? 'text' : 'password'}
                    value={password}
                    aria-invalid={Boolean(fieldErrors.password)}
                    onChange={(e) => {
                      setPassword(e.target.value);
                      if (fieldErrors.password) {
                        setFieldErrors((prev) => ({ ...prev, password: undefined }));
                      }
                    }}
                    placeholder="请输入登录密码"
                    autoComplete="new-password"
                    maxLength={128}
                    className={cn('pr-9', fieldErrors.password && 'border-[#DC2626] focus:border-[#DC2626]')}
                  />
                  <button
                    type="button"
                    aria-label={showPassword ? '隐藏密码' : '显示密码'}
                    onClick={() => setShowPassword((prev) => !prev)}
                    className="absolute right-2.5 inline-flex size-6 cursor-pointer items-center justify-center rounded text-[#64748B] transition-colors hover:bg-[#F1F5F9] hover:text-[#0F172A]"
                  >
                    {showPassword ? (
                      <EyeOff aria-hidden="true" className="size-3.5" />
                    ) : (
                      <Eye aria-hidden="true" className="size-3.5" />
                    )}
                  </button>
                </div>
                {fieldErrors.password && (
                  <p role="alert" className="text-xs text-[#DC2626]">{fieldErrors.password}</p>
                )}
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-medium text-[#334155]">角色</span>
                    {selfAdminLocked && (
                      <span className="inline-flex items-center gap-0.5 text-[10px] text-[#1D4ED8]">
                        <Lock aria-hidden="true" className="size-2.5" />
                        不可降权自身
                      </span>
                    )}
                  </div>
                  <Select
                    ariaLabel="角色"
                    value={roleCode}
                    disabled={!canAssignRoles || selfAdminLocked}
                    onValueChange={setRoleCode}
                    options={roleOptions}
                    className="h-9 w-full rounded-lg text-xs"
                  />
                </div>

                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-medium text-[#334155]">账号状态</span>
                    {editingSelf && (
                      <span className="inline-flex items-center gap-0.5 text-[10px] text-[#64748B]">
                        <Lock aria-hidden="true" className="size-2.5" />
                        不可禁用自身
                      </span>
                    )}
                  </div>
                  <Select
                    ariaLabel="账号状态"
                    value={status}
                    disabled={editingSelf}
                    onValueChange={(value) => setStatus(value as ConsoleUserStatus)}
                    options={STATUS_OPTIONS}
                    className="h-9 w-full rounded-lg text-xs"
                  />
                </div>
              </div>

              <div className="flex justify-end gap-2 pt-2">
                <Button type="button" variant="ghost" disabled={busy} onClick={() => setModal(null)}>
                  取消
                </Button>
                <Button type="submit" disabled={busy}>
                  {busy ? '保存中…' : '保存修改'}
                </Button>
              </div>
            </form>
          </DialogContent>
        ) : modal?.kind === 'revoke' ? (
          <DialogContent
            title={`强制下线 ${modal.user.username}？`}
            description="将立即撤销该用户全部活跃登录会话，已打开的对话流也会中断"
            className="max-w-md"
          >
            <div className="flex justify-end gap-2 pt-2">
              <Button variant="ghost" disabled={busy} onClick={() => setModal(null)}>
                取消
              </Button>
              <Button variant="danger" disabled={busy} onClick={handleConfirmRevoke}>
                {busy ? '处理中…' : '确认下线'}
              </Button>
            </div>
          </DialogContent>
        ) : modal?.kind === 'delete' ? (
          <DialogContent
            title={`确认删除用户 ${modal.user.username}？`}
            description="删除后将永久清除该账号的登录会话、对话记录、个人模型配置与知识库数据，此操作不可撤销"
            className="max-w-md"
          >
            <div className="flex justify-end gap-2 pt-2">
              <Button variant="ghost" disabled={busy} onClick={() => setModal(null)}>
                取消
              </Button>
              <Button variant="danger" disabled={busy} onClick={handleConfirmDelete}>
                {busy ? '删除中…' : '确认删除'}
              </Button>
            </div>
          </DialogContent>
        ) : null}
      </DialogRoot>
    </>
  );
}
