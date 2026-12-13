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
  Mail,
  Megaphone,
  Plus,
  Shield,
  SlidersHorizontal,
  Trash2,
  Users,
} from 'lucide-react';
import { toast } from 'sonner';
import type {
  AdminRoleRecord,
  AdminUserRecord,
  AnnouncementRecord,
  MailAccountRecord,
} from '@/protocol/console';
import { DataTable } from '@/shared/components/DataTable';
import { PillBadge } from '@/shared/components/PillBadge';
import { ModelCatalogPanel } from './ModelCatalogPanel';
import {
  createAnnouncement,
  createMailAccount,
  deleteAnnouncement,
  fetchAdminRoles,
  fetchAdminSettings,
  fetchAdminUsers,
  fetchAnnouncements,
  fetchMailAccounts,
  resetUserPassword,
  revealUserPasswordSec02,
  toggleAnnouncementPublished,
  updateAdminSettings,
} from './consoleApi';

type ConsoleTab = 'users' | 'roles' | 'models' | 'announcements' | 'settings' | 'mail';

const TABS: Array<{ id: ConsoleTab; label: string }> = [
  { id: 'users', label: '用户管理' },
  { id: 'roles', label: '角色权限' },
  { id: 'models', label: '模型目录' },
  { id: 'announcements', label: '公告管理' },
  { id: 'settings', label: '系统设置' },
  { id: 'mail', label: '邮件账号池' },
];

export function ConsoleWorkspace() {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<ConsoleTab>('users');
  const [revealedPasswords, setRevealedPasswords] = useState<Record<number, string>>({});
  const [resetTarget, setResetTarget] = useState<AdminUserRecord | null>(null);
  const [newPassword, setNewPassword] = useState('');
  const [announceTitle, setAnnounceTitle] = useState('');
  const [announceContent, setAnnounceContent] = useState('');

  // Mail account form
  const [mailName, setMailName] = useState('');
  const [mailHost, setMailHost] = useState('');
  const [mailPort, setMailPort] = useState('465');
  const [mailUseTls, setMailUseTls] = useState(true);
  const [mailUsername, setMailUsername] = useState('');
  const [mailPassword, setMailPassword] = useState('');
  const [mailFromEmail, setMailFromEmail] = useState('');
  const [mailFromName, setMailFromName] = useState('');
  const [mailPriority, setMailPriority] = useState('100');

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

  const { data: announcements = [], isLoading: loadingAnnouncements } = useQuery({
    queryKey: ['admin-announcements'],
    queryFn: fetchAnnouncements,
    enabled: activeTab === 'announcements',
  });

  const {
    data: adminSettings,
    isLoading: loadingSettings,
    isError: settingsError,
  } = useQuery({
    queryKey: ['admin-settings'],
    queryFn: fetchAdminSettings,
    enabled: activeTab === 'settings',
    retry: false,
  });

  const {
    data: mailAccounts = [],
    isLoading: loadingMailAccounts,
    isError: mailAccountsError,
  } = useQuery({
    queryKey: ['admin-mail-accounts'],
    queryFn: fetchMailAccounts,
    enabled: activeTab === 'mail',
    retry: false,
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
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '更新公告状态失败');
    },
  });

  const deleteAnnouncementMutation = useMutation({
    mutationFn: (id: string) => deleteAnnouncement(id),
    onSuccess: () => {
      toast.success('公告已删除');
      void queryClient.invalidateQueries({ queryKey: ['admin-announcements'] });
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '删除公告失败');
    },
  });

  const updateSettingsMutation = useMutation({
    mutationFn: (registrationEnabled: boolean) =>
      updateAdminSettings({ registration_enabled: registrationEnabled }),
    onSuccess: (updated) => {
      toast.success(updated.registration_enabled ? '已开放公开注册' : '已关闭公开注册');
      void queryClient.invalidateQueries({ queryKey: ['admin-settings'] });
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '更新系统设置失败');
    },
  });

  const createMailAccountMutation = useMutation({
    mutationFn: () => {
      const parsedPort = Number.parseInt(mailPort, 10);
      const parsedPriority = Number.parseInt(mailPriority, 10);
      return createMailAccount({
        name: mailName.trim(),
        smtp_host: mailHost.trim(),
        smtp_port: Number.isFinite(parsedPort) ? parsedPort : 465,
        use_tls: mailUseTls,
        username: mailUsername.trim(),
        password: mailPassword,
        from_email: mailFromEmail.trim(),
        from_name: mailFromName.trim() || undefined,
        enabled: true,
        priority: Number.isFinite(parsedPriority) ? parsedPriority : 100,
      });
    },
    onSuccess: () => {
      toast.success('邮件账号已添加（SMTP 密码已加密存储）');
      setMailName('');
      setMailHost('');
      setMailPort('465');
      setMailUseTls(true);
      setMailUsername('');
      setMailPassword('');
      setMailFromEmail('');
      setMailFromName('');
      setMailPriority('100');
      void queryClient.invalidateQueries({ queryKey: ['admin-mail-accounts'] });
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '新增邮件账号失败');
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
      {
        id: 'actions',
        header: '操作',
        enableSorting: false,
        cell: ({ row }) => (
          <button
            type="button"
            onClick={() => deleteAnnouncementMutation.mutate(row.original.id)}
            disabled={deleteAnnouncementMutation.isPending}
            className="inline-flex items-center gap-1 rounded-md border border-rose-200 px-2.5 py-1 text-xs font-medium text-rose-600 hover:bg-rose-50 disabled:opacity-50"
          >
            <Trash2 className="h-3.5 w-3.5" />
            删除
          </button>
        ),
      },
    ],
    [deleteAnnouncementMutation, toggleAnnouncementMutation],
  );

  const mailColumns = useMemo<ColumnDef<MailAccountRecord, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: '账号名称',
        cell: ({ row }) => (
          <div>
            <div className="font-medium text-slate-900">{row.original.name}</div>
            <div className="text-xs text-slate-400">{row.original.username}</div>
          </div>
        ),
      },
      {
        accessorKey: 'smtp_host',
        header: 'SMTP 服务器',
        cell: ({ row }) => (
          <div className="text-xs text-slate-700">
            <code>
              {row.original.smtp_host}:{row.original.smtp_port}
            </code>{' '}
            {row.original.use_tls ? <PillBadge tone="info">TLS</PillBadge> : null}
          </div>
        ),
      },
      {
        accessorKey: 'from_email',
        header: '发件人',
        cell: ({ row }) => (
          <div className="text-xs">
            <div className="text-slate-800">{row.original.from_email}</div>
            {row.original.from_name ? (
              <div className="text-slate-400">{row.original.from_name}</div>
            ) : null}
          </div>
        ),
      },
      {
        accessorKey: 'priority',
        header: '优先级',
      },
      {
        accessorKey: 'enabled',
        header: '状态',
        cell: ({ row }) => (
          <PillBadge tone={row.original.enabled ? 'success' : 'neutral'}>
            {row.original.enabled ? '启用' : '停用'}
          </PillBadge>
        ),
      },
      {
        accessorKey: 'last_error',
        header: '最近状态',
        enableSorting: false,
        cell: ({ row }) =>
          row.original.last_error ? (
            <span className="line-clamp-2 max-w-xs text-xs text-rose-600">
              {row.original.last_error}
            </span>
          ) : (
            <span className="text-xs text-slate-400">
              {row.original.last_used_at ? '正常' : '尚未使用'}
            </span>
          ),
      },
    ],
    [],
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

  function handleMailSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (
      !mailName.trim() ||
      !mailHost.trim() ||
      !mailUsername.trim() ||
      !mailPassword ||
      !mailFromEmail.trim()
    ) {
      toast.error('请完整填写账号名称、SMTP 主机、用户名、密码与发件人邮箱');
      return;
    }
    const parsedPort = Number.parseInt(mailPort, 10);
    if (!Number.isFinite(parsedPort) || parsedPort < 1 || parsedPort > 65535) {
      toast.error('SMTP 端口必须在 1-65535 之间');
      return;
    }
    createMailAccountMutation.mutate();
  }

  return (
    <div className="min-h-screen bg-slate-50">
      <header className="border-b border-slate-200 bg-white px-6 py-3.5">
        <div className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-3">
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

          <nav className="flex flex-wrap items-center gap-1 rounded-lg bg-slate-100 p-1">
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
                {tab.id === 'settings' ? <SlidersHorizontal className="h-3.5 w-3.5" /> : null}
                {tab.id === 'mail' ? <Mail className="h-3.5 w-3.5" /> : null}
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

        {activeTab === 'models' ? <ModelCatalogPanel /> : null}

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

        {activeTab === 'settings' ? (
          <div className="rounded-xl border border-slate-200 bg-white p-5">
            <div className="mb-4">
              <h2 className="text-sm font-semibold text-slate-900">系统受控开关</h2>
              <p className="mt-0.5 text-xs text-slate-500">
                动态控制高风险公开入口状态，修改后立即同步生效。
              </p>
            </div>

            {loadingSettings ? (
              <div className="py-8 text-center text-xs text-slate-400">正在加载系统设置...</div>
            ) : settingsError || !adminSettings ? (
              <div className="rounded-lg border border-dashed border-slate-200 p-8 text-center text-xs text-slate-400">
                暂无可用的系统设置数据，请确认后端设置接口已就绪。
              </div>
            ) : (
              <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-slate-100 bg-slate-50/70 px-4 py-3.5">
                <div>
                  <div className="flex items-center gap-2">
                    <span className="text-sm font-medium text-slate-900">
                      允许新用户公开注册（registration_enabled）
                    </span>
                    <PillBadge tone={adminSettings.registration_enabled ? 'success' : 'warning'}>
                      {adminSettings.registration_enabled ? '已开放' : '已关闭'}
                    </PillBadge>
                  </div>
                  <p className="mt-1 text-xs text-slate-500">
                    关闭后将拦截新用户注册与验证码发送请求，不影响现有账号登录。
                  </p>
                </div>

                <button
                  type="button"
                  onClick={() =>
                    updateSettingsMutation.mutate(!adminSettings.registration_enabled)
                  }
                  disabled={updateSettingsMutation.isPending}
                  className={`rounded-lg px-4 py-1.5 text-xs font-medium transition-colors disabled:opacity-50 ${
                    adminSettings.registration_enabled
                      ? 'border border-rose-200 bg-white text-rose-600 hover:bg-rose-50'
                      : 'bg-slate-900 text-white hover:bg-slate-800'
                  }`}
                >
                  {updateSettingsMutation.isPending
                    ? '更新中...'
                    : adminSettings.registration_enabled
                      ? '关闭注册'
                      : '开启注册'}
                </button>
              </div>
            )}
          </div>
        ) : null}

        {activeTab === 'mail' ? (
          <div className="space-y-6">
            <form
              onSubmit={handleMailSubmit}
              className="rounded-xl border border-slate-200 bg-white p-4"
            >
              <div className="mb-3">
                <div className="text-sm font-semibold text-slate-900">新增 SMTP 发信账号</div>
                <p className="mt-0.5 text-xs text-slate-500">
                  支持多组 SMTP 主备轮询，密码在服务端加密存储。
                </p>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
                <input
                  type="text"
                  value={mailName}
                  onChange={(e) => setMailName(e.target.value)}
                  placeholder="账号名称（如 主发信邮箱）"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="text"
                  value={mailHost}
                  onChange={(e) => setMailHost(e.target.value)}
                  placeholder="SMTP 主机（如 smtp.example.com）"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="number"
                  value={mailPort}
                  onChange={(e) => setMailPort(e.target.value)}
                  placeholder="端口（如 465）"
                  min={1}
                  max={65535}
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="number"
                  value={mailPriority}
                  onChange={(e) => setMailPriority(e.target.value)}
                  placeholder="优先级（越小越优先，默认 100）"
                  min={0}
                  max={10000}
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="text"
                  value={mailUsername}
                  onChange={(e) => setMailUsername(e.target.value)}
                  placeholder="SMTP 用户名"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="password"
                  value={mailPassword}
                  onChange={(e) => setMailPassword(e.target.value)}
                  placeholder="SMTP 密码 / 授权码"
                  autoComplete="off"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="email"
                  value={mailFromEmail}
                  onChange={(e) => setMailFromEmail(e.target.value)}
                  placeholder="发件人邮箱（From Email）"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
                <input
                  type="text"
                  value={mailFromName}
                  onChange={(e) => setMailFromName(e.target.value)}
                  placeholder="发件人显示名（可选）"
                  className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
                />
              </div>

              <div className="mt-3 flex flex-wrap items-center justify-between gap-3">
                <label className="inline-flex items-center gap-2 text-xs text-slate-600">
                  <input
                    type="checkbox"
                    checked={mailUseTls}
                    onChange={(e) => setMailUseTls(e.target.checked)}
                    className="rounded border-slate-300"
                  />
                  启用 TLS 加密传输
                </label>

                <button
                  type="submit"
                  disabled={createMailAccountMutation.isPending}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-slate-900 px-4 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
                >
                  <Plus className="h-3.5 w-3.5" />
                  {createMailAccountMutation.isPending ? '保存中...' : '添加邮件账号'}
                </button>
              </div>
            </form>

            {mailAccountsError ? (
              <div className="rounded-xl border border-dashed border-slate-200 bg-white p-8 text-center text-xs text-slate-400">
                暂无可用的邮件账号池数据，请确认后端邮件账号接口已就绪。
              </div>
            ) : (
              <DataTable
                data={mailAccounts}
                columns={mailColumns}
                isLoading={loadingMailAccounts}
                searchPlaceholder="搜索邮件账号或 SMTP 主机"
                emptyText="暂无邮件账号配置"
              />
            )}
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
