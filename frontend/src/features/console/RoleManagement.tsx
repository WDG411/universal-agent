import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Pencil, Plus, ShieldCheck, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { RoleItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import {
  useConsolePermissions,
  useConsoleRoles,
  useCreateRole,
  useDeleteRole,
  useUpdateRole,
} from './api';
import { PermissionTree } from './PermissionTree';

type EditorState =
  | { kind: 'create' }
  | { kind: 'edit'; role: RoleItem }
  | { kind: 'delete'; role: RoleItem };

const ADMIN_CORE_PERMISSIONS = new Set<string>([
  PERMISSIONS.CONSOLE_ACCESS,
  PERMISSIONS.CONSOLE_USERS_READ,
  PERMISSIONS.CONSOLE_USERS_ASSIGN_ROLES,
  PERMISSIONS.CONSOLE_ROLES_READ,
  PERMISSIONS.CONSOLE_ROLES_WRITE,
]);

const byText = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

export function RoleManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_ROLES_WRITE);

  const rolesQuery = useConsoleRoles();
  const permsQuery = useConsolePermissions();
  const createMutation = useCreateRole();
  const updateMutation = useUpdateRole();
  const deleteMutation = useDeleteRole();

  const [editor, setEditor] = useState<EditorState | null>(null);
  const [code, setCode] = useState('');
  const [name, setName] = useState('');
  const [description, setDescription] = useState('');
  const [selectedPerms, setSelectedPerms] = useState<string[]>([]);

  const busy = createMutation.isPending || updateMutation.isPending || deleteMutation.isPending;

  const openCreate = useCallback(() => {
    setCode('');
    setName('');
    setDescription('');
    setSelectedPerms([PERMISSIONS.CONSOLE_ACCESS]);
    setEditor({ kind: 'create' });
  }, []);

  const openEdit = useCallback((role: RoleItem) => {
    setCode(role.code);
    setName(role.name);
    setDescription(role.description);
    setSelectedPerms(role.permissions);
    setEditor({ kind: 'edit', role });
  }, []);

  const filters = useMemo<TableColumnFilter<RoleItem>[]>(
    () => [
      {
        column: 'type',
        label: '类型',
        options: [
          { value: 'system', label: '系统内置' },
          { value: 'custom', label: '自定义' },
        ],
        valueOf: (row) => (row.is_system ? 'system' : 'custom'),
      },
    ],
    [],
  );

  const columns = useMemo<ColumnDef<RoleItem, unknown>[]>(() => {
    const cols: ColumnDef<RoleItem, unknown>[] = [
      {
        id: 'name',
        header: '角色',
        accessorKey: 'name',
        enableSorting: true,
        sortingFn: (a, b) => byText.compare(a.original.name, b.original.name),
        meta: { widthClass: 'w-[22%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="inline-flex flex-col items-center gap-0.5">
              <div className="inline-flex items-center gap-1.5">
                {item.code === 'admin' && <ShieldCheck aria-hidden="true" className="size-3.5 text-[#1D4ED8]" />}
                <span className="text-[13px] font-medium text-[#0F172A]">{item.name}</span>
              </div>
              <span className="font-mono text-[11px] text-[#64748B]">{item.code}</span>
            </div>
          );
        },
      },
      {
        id: 'type',
        header: '类型',
        enableSorting: false,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span
            className={cn(
              'inline-flex items-center rounded-full px-2 py-0.5 text-[11px] font-medium whitespace-nowrap',
              row.original.is_system
                ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                : 'bg-[#F1F5F9] text-[#475569]',
            )}
          >
            {row.original.is_system ? '系统内置' : '自定义'}
          </span>
        ),
      },
      {
        id: 'description',
        header: '说明',
        enableSorting: false,
        meta: { widthClass: 'w-[28%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <p className="mx-auto max-w-[260px] truncate text-xs text-[#475569]" title={row.original.description}>
            {row.original.description || '—'}
          </p>
        ),
      },
      {
        id: 'permissions',
        header: '已绑定权限',
        enableSorting: false,
        meta: { widthClass: 'w-[14%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="inline-flex items-center rounded-full bg-[#F8FAFC] px-2.5 py-0.5 font-mono text-xs font-medium text-[#334155] ring-1 ring-[#E2E8F0]">
            {row.original.permissions.length} 项
          </span>
        ),
      },
      {
        id: 'user_count',
        header: '关联用户',
        accessorKey: 'user_count',
        enableSorting: true,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-[#475569]">{row.original.user_count}</span>
        ),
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
                className="size-8"
                aria-label={`编辑角色 ${item.name}`}
                title="编辑角色与权限"
                onClick={() => openEdit(item)}
              >
                <Pencil aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:text-[#DC2626]"
                disabled={item.is_system}
                aria-label={`删除角色 ${item.name}`}
                title={item.is_system ? '系统内置角色不可删除' : '删除角色'}
                onClick={() => setEditor({ kind: 'delete', role: item })}
              >
                <Trash2 aria-hidden="true" className="size-3.5" />
              </Button>
            </div>
          );
        },
      });
    }

    return cols;
  }, [canWrite, openEdit]);

  function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmedCode = code.trim();
    const trimmedName = name.trim();
    if (!trimmedName) {
      toast.error('请填写角色名称');
      return;
    }

    if (editor?.kind === 'create') {
      if (!/^[a-z][a-z0-9_-]{1,39}$/.test(trimmedCode)) {
        toast.error('角色标识需以小写字母开头，仅含小写字母、数字、下划线或连字符（2–40 位）');
        return;
      }
      createMutation.mutate(
        { code: trimmedCode, name: trimmedName, description: description.trim(), permissions: selectedPerms },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success(`已创建角色 ${trimmedName}`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '创建角色失败');
          },
        },
      );
      return;
    }

    if (editor?.kind === 'edit') {
      updateMutation.mutate(
        { code: editor.role.code, name: trimmedName, description: description.trim(), permissions: selectedPerms },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success(`已保存角色 ${trimmedName}`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '更新角色失败');
          },
        },
      );
    }
  }

  function handleDelete() {
    if (editor?.kind !== 'delete') return;
    deleteMutation.mutate(
      { code: editor.role.code },
      {
        onSuccess: () => {
          setEditor(null);
          toast.success(`已删除角色 ${editor.role.name}`);
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '删除角色失败');
        },
      },
    );
  }

  const getRowId = useCallback((row: RoleItem) => row.code, []);
  const searchText = useCallback(
    (row: RoleItem) => `${row.name} ${row.code} ${row.description}`,
    [],
  );

  if (rolesQuery.isPending) {
    return (
      <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
        正在加载角色列表…
      </div>
    );
  }

  if (rolesQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{rolesQuery.error instanceof ApiError ? rolesQuery.error.message : '加载角色列表失败'}</span>
        <Button size="sm" variant="outline" onClick={() => void rolesQuery.refetch()}>重试</Button>
      </div>
    );
  }

  const isEditingAdmin = editor?.kind === 'edit' && editor.role.code === 'admin';

  return (
    <>
      <DataTable
        label="角色"
        data={rolesQuery.data ?? []}
        columns={columns}
        getRowId={getRowId}
        filters={filters}
        searchText={searchText}
        searchPlaceholder="搜索角色名称、标识或说明"
        action={
          canWrite ? (
            <Button size="sm" onClick={openCreate}>
              <Plus aria-hidden="true" className="size-3.5" />
              新建角色
            </Button>
          ) : undefined
        }
      />

      <DialogRoot open={Boolean(editor)} onOpenChange={(open) => !open && !busy && setEditor(null)}>
        {editor?.kind === 'delete' ? (
          <DialogContent
            title={`删除角色「${editor.role.name}」？`}
            description="删除后该角色将从所有关联用户中移除，操作不可恢复。"
            className="max-w-md"
          >
            <div className="flex justify-end gap-2 pt-2">
              <Button variant="ghost" disabled={busy} onClick={() => setEditor(null)}>
                取消
              </Button>
              <Button variant="danger" disabled={busy} onClick={handleDelete}>
                {busy ? '删除中…' : '确认删除'}
              </Button>
            </div>
          </DialogContent>
        ) : editor ? (
          <DialogContent
            title={editor.kind === 'create' ? '新建角色' : `编辑角色 · ${editor.role.name}`}
            description="在权限树中勾选模块或细粒度权限点，保存后立即对关联用户生效。"
            className="max-w-lg"
          >
            <form className="space-y-4" onSubmit={handleSubmit}>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <label htmlFor="role-code" className="text-xs font-medium text-[#334155]">
                    角色标识
                  </label>
                  <Input
                    id="role-code"
                    value={code}
                    onChange={(e) => setCode(e.target.value)}
                    disabled={editor.kind === 'edit'}
                    placeholder="例如 ops_editor"
                    maxLength={40}
                    required
                    className="font-mono"
                  />
                </div>
                <div className="space-y-1.5">
                  <label htmlFor="role-name" className="text-xs font-medium text-[#334155]">
                    角色名称
                  </label>
                  <Input
                    id="role-name"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder="例如 公告运营"
                    maxLength={80}
                    required
                  />
                </div>
              </div>

              <div className="space-y-1.5">
                <label htmlFor="role-desc" className="text-xs font-medium text-[#334155]">
                  角色说明
                </label>
                <Input
                  id="role-desc"
                  value={description}
                  onChange={(e) => setDescription(e.target.value)}
                  placeholder="简要说明该角色的职责边界"
                  maxLength={255}
                />
              </div>

              <PermissionTree
                key={editor.kind === 'edit' ? editor.role.code : 'create'}
                permissions={permsQuery.data ?? []}
                selected={selectedPerms}
                lockedCodes={isEditingAdmin ? ADMIN_CORE_PERMISSIONS : undefined}
                onChange={setSelectedPerms}
              />

              <div className="flex justify-end gap-2 pt-1">
                <Button type="button" variant="ghost" disabled={busy} onClick={() => setEditor(null)}>
                  取消
                </Button>
                <Button type="submit" disabled={busy}>
                  {busy ? '保存中…' : '保存'}
                </Button>
              </div>
            </form>
          </DialogContent>
        ) : null}
      </DialogRoot>
    </>
  );
}
