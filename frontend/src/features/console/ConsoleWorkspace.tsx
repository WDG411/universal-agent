import { useMemo, useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { ColumnDef } from '@tanstack/react-table';
import {
  ArrowLeft,
  Cpu,
  Eye,
  EyeOff,
  KeyRound,
  Megaphone,
  Shield,
  Users,
} from 'lucide-react';
import { toast } from 'sonner';
import type {
  AdminRoleRecord,
  AdminUserRecord,
  AnnouncementRecord,
  ModelCatalogItem,
} from '@/protocol/console';
import { DataTable } from '@/shared/components/DataTable';
import { PillBadge } from '@/shared/components/PillBadge';
import {
  createAnnouncement,
  fetchAdminRoles,
  fetchAdminUsers,
  fetchAnnouncements,
  fetchModelCatalog,
  resetUserPassword,
  revealUserPasswordSec02,
  toggleAnnouncementPublished,
  toggleModelCatalogEnabled,
} from './consoleApi';

type ConsoleTab = 'users' | 'roles' | 'models' | 'announcements';

const TABS: Array<{ id: ConsoleTab; label: string }> = [
  { id: 'users', label: '用户管理' },
  { id: 'roles', label: '角色权限' },
  { id: 'models', label: '模型目录' },
  { id: 'announcements', label: '公告管理' },
];

export function ConsoleWorkspace() {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<ConsoleTab>('users');
  const [revealedPasswords, setRevealedPasswords] = useState<Record<number, string>>({});
  const [resetTarget, setResetTarget] = useState<AdminUserRecord | null>(null);
  const [newPassword, setNewPassword] = useState('');
  const [announceTitle, setAnnounceTitle] = useState('');
  const [announceContent, setAnnounceContent] = useState('');

  const { data: users = [], isLoading: loadingUsers } = useQuery({
    queryKey: ['admin-users'],
    queryFn: fetchAdminUsers,
    enabled: activeTab === 'users',
  });

  const { data: roles = [], isLoading: loadingRoles } = useQuery({
    queryKey: ['admin-roles'],
    queryFn: fetchAdminRoles,
    enabled: activeTab === 'roles',
  });

  const { data: models = [], isLoading: loadingModels } = useQuery({
    queryKey: ['admin-models'],
    queryFn: fetchModelCatalog,
    enabled: activeTab === 'models',
  });

  const { data: announcements = [], isLoading: loadingAnnouncements } = useQuery({
    queryKey: ['admin-announcements'],
    queryFn: fetchAnnouncements,
    enabled: activeTab === 'announcements',
  });

  const revealMutation = useMutation({
    mutationFn: (userId: number) => revealUserPasswordSec02(userId),
    onSuccess: (plaintext, userId) => {
      setRevealedPasswords((prev) => ({ ...prev, [userId]: plaintext }));
      toast.success('已通过 SEC-02 本地解密查看');
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '安全解密失败');
    },
  });

  const resetPasswordMutation = useMutation({
    mutationFn: ({ userId, password }: { userId: number; password: string }) =>
      resetUserPassword(userId, { new_password: password }),
    onSuccess: (_data, vars) => {
      toast.success('用户密码已重置');
      setRevealedPasswords((prev) => {
        const next = { ...prev };
        delete next[vars.userId];
        return next;
      });
      setResetTarget(null);
      setNewPassword('');
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '重置密码失败');
    },
  });

  const toggleModelMutation = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      toggleModelCatalogEnabled(id, enabled),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['admin-models'] });
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '更新模型状态失败');
    },
  });

  const createAnnouncementMutation = useMutation({
    mutationFn: () =>
      createAnnouncement({
        title: announceTitle.trim(),
        content: announceContent.trim(),
        level: 'info',
        published: true,
      }),
    onSuccess: () => {
      toast.success('公告已发布');
      setAnnounceTitle('');
      setAnnounceContent('');
      void queryClient.invalidateQueries({ queryKey: ['admin-announcements'] });
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '发布公告失败');
    },
  });

  const toggleAnnouncementMutation = useMutation({
    mutationFn: ({ id, published }: { id: string; published: boolean }) =>
      toggleAnnouncementPublished(id, published),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['admin-announcements'] });
    },
  });

  const userColumns = useMemo<ColumnDef<AdminUserRecord, unknown>[]>(
    () => [
      {
        accessorKey: 'username',
        header: '用户',
        cell: ({ row }) => (
          <div>
            <div className="font-medium text-slate-900">{row.original.display_name}</div>
            <div className="text-xs text-slate-400">
              @{row.original.username} · {row.original.email}
            </div>
          </div>
        ),
      },
      {
        accessorKey: 'role',
        header: '角色',
        cell: ({ row }) => (
          <PillBadge tone={row.original.role === 'admin' ? 'info' : 'neutral'}>
            {row.original.role}
          </PillBadge>
        ),
      },
      {
        accessorKey: 'is_active',
        header: '状态',
        cell: ({ row }) => (
          <PillBadge tone={row.original.is_active ? 'success' : 'danger'}>
            {row.original.is_active ? '启用' : '停用'}
          </PillBadge>
        ),
      },
      {
        id: 'sec02_password',
        header: '加密凭据 (SEC-02)',
        enableSorting: false,
        cell: ({ row }) => {
          const userId = row.original.id;
          const plaintext = revealedPasswords[userId];
          return (
            <div className="flex items-center gap-2">
              {plaintext ? (
                <>
                  <code className="rounded bg-slate-100 px-2 py-0.5 text-xs text-slate-800">
                    {plaintext}
                  </code>
                  <button
                    type="button"
                    onClick={() =>
                      setRevealedPasswords((prev) => {
                        const next = { ...prev };
                        delete next[userId];
                        return next;
                      })
                    }
                    className="inline-flex items-center gap-1 rounded-md border border-slate-200 px-2 py-1 text-xs text-slate-600 hover:bg-slate-50"
                  >
                    <EyeOff className="h-3.5 w-3.5" />
                    隐藏
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  onClick={() => revealMutation.mutate(userId)}
                  disabled={revealMutation.isPending}
                  className="inline-flex items-center gap-1 rounded-md border border-slate-200 px-2 py-1 text-xs font-medium text-slate-700 hover:bg-slate-50"
                >
                  <Eye className="h-3.5 w-3.5" />
                  解密查看
                </button>
              )}

              <button
                type="button"
                onClick={() => {
                  setResetTarget(row.original);
                  setNewPassword('');
                }}
                className="inline-flex items-center gap-1 rounded-md border border-slate-200 px-2 py-1 text-xs font-medium text-slate-700 hover:bg-slate-50"
              >
                <KeyRound className="h-3.5 w-3.5" />
                重置密码
              </button>
            </div>
          );
        },
      },
    ],
    [revealMutation, revealedPasswords],
  );

  const roleColumns = useMemo<ColumnDef<AdminRoleRecord, unknown>[]>(
    () => [
      { accessorKey: 'display_name', header: '角色名称' },
      { accessorKey: 'role', header: '标识' },
      { accessorKey: 'description', header: '说明' },
      {
        accessorKey: 'permissions',
        header: '权限项',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.permissions.map((perm) => (
              <PillBadge key={perm}>{perm}</PillBadge>
            ))}
          </div>
        ),
      },
      { accessorKey: 'member_count', header: '成员数' },
    ],
    [],
  );

  const modelColumns = useMemo<ColumnDef<ModelCatalogItem, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: '模型名称',
        cell: ({ row }) => (
          <div className="flex items-center gap-2">
            <span className="font-medium text-slate-900">{row.original.name}</span>
            {row.original.is_free ? <PillBadge>免费</PillBadge> : null}
          </div>
        ),
      },
      { accessorKey: 'provider', header: '提供方' },
      {
        accessorKey: 'context_window',
        header: '上下文窗口',
        cell: ({ row }) => <span>{Math.round(row.original.context_window / 1024)}K</span>,
      },
      {
        accessorKey: 'enabled',
        header: '状态',
        cell: ({ row }) => (
          <button
            type="button"
            onClick={() =>
              toggleModelMutation.mutate({
                id: row.original.id,
                enabled: !row.original.enabled,
              })
            }
            className="rounded-md border border-slate-200 px-2.5 py-1 text-xs font-medium text-slate-700 hover:bg-slate-50"
          >
            {row.original.enabled ? '已启用' : '已停用'}
          </button>
        ),
      },
    ],
    [toggleModelMutation],
  );

  const announcementColumns = useMemo<ColumnDef<AnnouncementRecord, unknown>[]>(
    () => [
      { accessorKey: 'title', header: '标题' },
      {
        accessorKey: 'content',
        header: '内容',
        cell: ({ row }) => (
          <span className="line-clamp-2 max-w-md text-xs text-slate-600">
            {row.original.content}
          </span>
        ),
      },
      {
        accessorKey: 'level',
        header: '级别',
        cell: ({ row }) => (
          <PillBadge tone={row.original.level === 'warning' ? 'warning' : 'info'}>
            {row.original.level}
          </PillBadge>
        ),
      },
      {
        accessorKey: 'published',
        header: '发布状态',
        cell: ({ row }) => (
          <button
            type="button"
            onClick={() =>
              toggleAnnouncementMutation.mutate({
                id: row.original.id,
                published: !row.original.published,
              })
            }
            className="rounded-md border border-slate-200 px-2.5 py-1 text-xs font-medium text-slate-700 hover:bg-slate-50"
          >
            {row.original.published ? '已发布' : '草稿'}
          </button>
        ),
      },
    ],
    [toggleAnnouncementMutation],
  );

  function handleResetSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!resetTarget || newPassword.length < 6) {
      toast.error('新密码至少需要 6 位字符');
      return;
    }
    resetPasswordMutation.mutate({ userId: resetTarget.id, password: newPassword });
  }

  function handleAnnouncementSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!announceTitle.trim() || !announceContent.trim()) {
      toast.error('请填写公告标题与内容');
      return;
    }
    createAnnouncementMutation.mutate();
  }

  return (
    <div className="min-h-screen bg-slate-50">
      <header className="border-b border-slate-200 bg-white px-6 py-3.5">
        <div className="mx-auto flex max-w-7xl items-center justify-between">
          <div className="flex items-center gap-3">
            <Link
              to="/"
              className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
            >
              <ArrowLeft className="h-3.5 w-3.5" />
              返回对话
            </Link>
            <h1 className="text-base font-semibold text-slate-900">管理员控制台</h1>
          </div>

          <nav className="flex items-center gap-1 rounded-lg bg-slate-100 p-1">
            {TABS.map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setActiveTab(tab.id)}
                className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors ${
                  activeTab === tab.id
                    ? 'bg-white text-slate-900 shadow-xs'
                    : 'text-slate-600 hover:text-slate-900'
                }`}
              >
                {tab.id === 'users' ? <Users className="h-3.5 w-3.5" /> : null}
                {tab.id === 'roles' ? <Shield className="h-3.5 w-3.5" /> : null}
                {tab.id === 'models' ? <Cpu className="h-3.5 w-3.5" /> : null}
                {tab.id === 'announcements' ? <Megaphone className="h-3.5 w-3.5" /> : null}
                {tab.label}
              </button>
            ))}
          </nav>
        </div>
      </header>

      <main className="mx-auto max-w-7xl space-y-6 px-6 py-6">
        {activeTab === 'users' ? (
          <DataTable
            data={users}
            columns={userColumns}
            isLoading={loadingUsers}
            searchPlaceholder="搜索用户名或邮箱"
            emptyText="暂无用户记录"
          />
        ) : null}

        {activeTab === 'roles' ? (
          <DataTable
            data={roles}
            columns={roleColumns}
            isLoading={loadingRoles}
            searchPlaceholder="搜索角色"
            emptyText="暂无角色配置"
          />
        ) : null}

        {activeTab === 'models' ? (
          <DataTable
            data={models}
            columns={modelColumns}
            isLoading={loadingModels}
            searchPlaceholder="搜索模型名称或提供方"
            emptyText="暂无模型记录"
          />
        ) : null}

        {activeTab === 'announcements' ? (
          <div className="space-y-6">
            <form
              onSubmit={handleAnnouncementSubmit}
              className="rounded-xl border border-slate-200 bg-white p-4"
            >
              <div className="mb-3 text-sm font-semibold text-slate-900">发布新公告</div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <input
                  type="text"
                  value={announceTitle}
                  onChange={(e) => setAnnounceTitle(e.target.value)}
                  placeholder="公告标题"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="text"
                  value={announceContent}
                  onChange={(e) => setAnnounceContent(e.target.value)}
                  placeholder="公告正文内容"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none sm:col-span-2"
                />
              </div>
              <div className="mt-3 flex justify-end">
                <button
                  type="submit"
                  disabled={createAnnouncementMutation.isPending}
                  className="rounded-lg bg-slate-900 px-4 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
                >
                  发布公告
                </button>
              </div>
            </form>

            <DataTable
              data={announcements}
              columns={announcementColumns}
              isLoading={loadingAnnouncements}
              searchPlaceholder="搜索公告"
              emptyText="暂无公告记录"
            />
          </div>
        ) : null}
      </main>

      {resetTarget ? (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/50 p-4"
          role="dialog"
          aria-modal="true"
        >
          <form
            onSubmit={handleResetSubmit}
            className="w-full max-w-sm rounded-2xl border border-slate-200 bg-white p-6 shadow-xl"
          >
            <h2 className="text-base font-semibold text-slate-900">
              重置密码 · {resetTarget.display_name}
            </h2>
            <p className="mt-1 text-xs text-slate-500">
              新密码将通过加密存储策略写入并立即可用于登录
            </p>
            <input
              type="password"
              value={newPassword}
              onChange={(e) => setNewPassword(e.target.value)}
              placeholder="请输入至少 6 位新密码"
              className="mt-4 w-full rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
            />
            <div className="mt-4 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setResetTarget(null)}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
              >
                取消
              </button>
              <button
                type="submit"
                disabled={resetPasswordMutation.isPending}
                className="rounded-lg bg-slate-900 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
              >
                确认重置
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}

export default ConsoleWorkspace;
