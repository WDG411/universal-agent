import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Eye, EyeOff, Pencil, Plus, Send, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { MailAccountItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import {
  useConsoleMailAccounts,
  useCreateMailAccount,
  useDeleteMailAccount,
  useTestMailAccount,
  useToggleMailAccount,
  useUpdateMailAccount,
} from './api';

type EditorState =
  | { kind: 'create' }
  | { kind: 'edit'; item: MailAccountItem }
  | { kind: 'test'; item: MailAccountItem }
  | { kind: 'delete'; item: MailAccountItem };

const SMTP_PRESETS = [
  { label: 'QQ 邮箱', host: 'smtp.qq.com', port: 465, useTls: true },
  { label: '163 邮箱', host: 'smtp.163.com', port: 465, useTls: true },
  { label: 'Gmail', host: 'smtp.gmail.com', port: 587, useTls: true },
  { label: 'Resend', host: 'smtp.resend.com', port: 465, useTls: true },
] as const;

function formatDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function MailManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_MAIL_WRITE);

  const listQuery = useConsoleMailAccounts();
  const createMutation = useCreateMailAccount();
  const updateMutation = useUpdateMailAccount();
  const toggleMutation = useToggleMailAccount();
  const deleteMutation = useDeleteMailAccount();
  const testMutation = useTestMailAccount();

  const [editor, setEditor] = useState<EditorState | null>(null);
  const [name, setName] = useState('');
  const [smtpHost, setSmtpHost] = useState('smtp.qq.com');
  const [smtpPort, setSmtpPort] = useState('465');
  const [useTls, setUseTls] = useState(true);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [fromEmail, setFromEmail] = useState('');
  const [fromName, setFromName] = useState('Universal Agent');
  const [priority, setPriority] = useState('100');
  const [enabled, setEnabled] = useState(true);
  const [testRecipient, setTestRecipient] = useState('');

  const busy =
    createMutation.isPending ||
    updateMutation.isPending ||
    deleteMutation.isPending ||
    testMutation.isPending;

  const openCreate = useCallback(() => {
    setName('');
    setSmtpHost('smtp.qq.com');
    setSmtpPort('465');
    setUseTls(true);
    setUsername('');
    setPassword('');
    setShowPassword(false);
    setFromEmail('');
    setFromName('Universal Agent');
    setPriority('100');
    setEnabled(true);
    setEditor({ kind: 'create' });
  }, []);

  const openEdit = useCallback((item: MailAccountItem) => {
    setName(item.name);
    setSmtpHost(item.smtp_host);
    setSmtpPort(String(item.smtp_port));
    setUseTls(item.use_tls);
    setUsername(item.username);
    setPassword('');
    setShowPassword(false);
    setFromEmail(item.from_email);
    setFromName(item.from_name);
    setPriority(String(item.priority));
    setEnabled(item.enabled);
    setEditor({ kind: 'edit', item });
  }, []);

  const openTest = useCallback(
    (item: MailAccountItem) => {
      setTestRecipient(currentUser?.email ?? '');
      setEditor({ kind: 'test', item });
    },
    [currentUser?.email],
  );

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
                正常 · {formatDate(item.last_used_at)}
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
                onClick={() => openTest(item)}
              >
                <Send aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8"
                aria-label={`编辑发信邮箱 ${item.name}`}
                title="编辑配置"
                onClick={() => openEdit(item)}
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
  }, [canWrite, handleToggle, openEdit, openTest, toggleMutation.isPending, toggleMutation.variables?.id]);

  function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const portNum = Number(smtpPort);
    const prioNum = Number(priority);
    if (!Number.isInteger(portNum) || portNum < 1 || portNum > 65535) {
      toast.error('请输入有效的 SMTP 端口（1–65535）');
      return;
    }
    if (!Number.isInteger(prioNum) || prioNum < 0 || prioNum > 10000) {
      toast.error('优先级需为 0–10000 的整数（数字越小越优先）');
      return;
    }

    if (editor?.kind === 'create') {
      if (!password.trim()) {
        toast.error('请输入 SMTP 密码或授权码');
        return;
      }
      createMutation.mutate(
        {
          name: name.trim(),
          smtp_host: smtpHost.trim(),
          smtp_port: portNum,
          use_tls: useTls,
          username: username.trim(),
          password,
          from_email: fromEmail.trim().toLowerCase(),
          from_name: fromName.trim() || 'Universal Agent',
          enabled,
          priority: prioNum,
        },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success(`已添加发信邮箱「${name.trim()}」`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '添加发信邮箱失败');
          },
        },
      );
      return;
    }

    if (editor?.kind === 'edit') {
      updateMutation.mutate(
        {
          id: editor.item.id,
          name: name.trim(),
          smtp_host: smtpHost.trim(),
          smtp_port: portNum,
          use_tls: useTls,
          username: username.trim(),
          password: password || null,
          from_email: fromEmail.trim().toLowerCase(),
          from_name: fromName.trim() || 'Universal Agent',
          enabled,
          priority: prioNum,
        },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success(`已保存发信邮箱「${name.trim()}」`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '更新发信邮箱失败');
          },
        },
      );
    }
  }

  function handleSendTest(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (editor?.kind !== 'test') return;
    testMutation.mutate(
      { id: editor.item.id, to_email: testRecipient.trim().toLowerCase() },
      {
        onSuccess: () => {
          setEditor(null);
          toast.success(`测试邮件已发送至 ${testRecipient.trim()}`);
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '测试邮件发送失败');
        },
      },
    );
  }

  function handleDelete() {
    if (editor?.kind !== 'delete') return;
    deleteMutation.mutate(
      { id: editor.item.id },
      {
        onSuccess: () => {
          setEditor(null);
          toast.success(`已删除发信邮箱「${editor.item.name}」`);
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '删除发信邮箱失败');
        },
      },
    );
  }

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
            <Button size="sm" onClick={openCreate}>
              <Plus aria-hidden="true" className="size-3.5" />
              新增发信邮箱
            </Button>
          ) : undefined
        }
      />

      <DialogRoot open={Boolean(editor)} onOpenChange={(open) => !open && !busy && setEditor(null)}>
        {editor?.kind === 'delete' ? (
          <DialogContent
            title={`删除发信邮箱「${editor.item.name}」？`}
            description="删除后将无法恢复，请确保邮箱池中至少保留一个可用的发信账号。"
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
        ) : editor?.kind === 'test' ? (
          <DialogContent
            title={`测试发信 · ${editor.item.name}`}
            description={`使用 ${editor.item.from_email}（${editor.item.smtp_host}:${editor.item.smtp_port}）发送一封测试邮件。`}
            className="max-w-md"
          >
            <form className="space-y-4" onSubmit={handleSendTest}>
              <div className="space-y-1.5">
                <label htmlFor="mail-test-to" className="text-xs font-medium text-[#334155]">
                  收件测试邮箱
                </label>
                <Input
                  id="mail-test-to"
                  type="email"
                  value={testRecipient}
                  onChange={(e) => setTestRecipient(e.target.value)}
                  placeholder="输入你的测试收件邮箱"
                  required
                />
              </div>
              <div className="flex justify-end gap-2 pt-1">
                <Button type="button" variant="ghost" disabled={busy} onClick={() => setEditor(null)}>
                  取消
                </Button>
                <Button type="submit" disabled={busy}>
                  {busy ? '发送中…' : '发送测试邮件'}
                </Button>
              </div>
            </form>
          </DialogContent>
        ) : editor ? (
          <DialogContent
            title={editor.kind === 'create' ? '新增发信邮箱' : `编辑发信邮箱 · ${editor.item.name}`}
            description="邮箱池按优先级与轮询顺序发信，单个账号发送失败时自动切换至下一个启用账号。"
            className="max-w-lg"
          >
            <form className="space-y-3.5" onSubmit={handleSubmit}>
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-[11px] font-medium text-[#64748B]">快捷预设：</span>
                {SMTP_PRESETS.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    onClick={() => {
                      setSmtpHost(preset.host);
                      setSmtpPort(String(preset.port));
                      setUseTls(preset.useTls);
                    }}
                    className="cursor-pointer rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[11px] font-medium text-[#475569] transition-colors hover:border-[#1D4ED8] hover:bg-[#EFF6FF] hover:text-[#1D4ED8]"
                  >
                    {preset.label}
                  </button>
                ))}
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <label htmlFor="mail-name" className="text-xs font-medium text-[#334155]">
                    配置名称
                  </label>
                  <Input
                    id="mail-name"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder="例如 QQ 邮箱主号"
                    maxLength={80}
                    required
                  />
                </div>
                <div className="space-y-1.5">
                  <label htmlFor="mail-priority" className="text-xs font-medium text-[#334155]">
                    优先级（越小越优先）
                  </label>
                  <Input
                    id="mail-priority"
                    type="number"
                    min={0}
                    max={10000}
                    value={priority}
                    onChange={(e) => setPriority(e.target.value)}
                    required
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div className="space-y-1.5 sm:col-span-2">
                  <label htmlFor="mail-host" className="text-xs font-medium text-[#334155]">
                    SMTP 主机
                  </label>
                  <Input
                    id="mail-host"
                    value={smtpHost}
                    onChange={(e) => setSmtpHost(e.target.value)}
                    placeholder="smtp.qq.com"
                    className="font-mono"
                    required
                  />
                </div>
                <div className="space-y-1.5">
                  <label htmlFor="mail-port" className="text-xs font-medium text-[#334155]">
                    端口
                  </label>
                  <Input
                    id="mail-port"
                    type="number"
                    min={1}
                    max={65535}
                    value={smtpPort}
                    onChange={(e) => setSmtpPort(e.target.value)}
                    className="font-mono"
                    required
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <label htmlFor="mail-user" className="text-xs font-medium text-[#334155]">
                    SMTP 登录账号
                  </label>
                  <Input
                    id="mail-user"
                    value={username}
                    onChange={(e) => {
                      setUsername(e.target.value);
                      if (!fromEmail) setFromEmail(e.target.value);
                    }}
                    placeholder="通常是完整邮箱地址"
                    required
                  />
                </div>
                <div className="space-y-1.5">
                  <label htmlFor="mail-pass" className="text-xs font-medium text-[#334155]">
                    SMTP 授权码 / 密码
                  </label>
                  <div className="relative flex items-center">
                    <Input
                      id="mail-pass"
                      type={showPassword ? 'text' : 'password'}
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                      placeholder={editor.kind === 'edit' ? '••••••••（留空保持不变）' : '输入邮箱授权码'}
                      autoComplete="new-password"
                      required={editor.kind === 'create'}
                      className="pr-9"
                    />
                    <button
                      type="button"
                      aria-label={showPassword ? '隐藏授权码' : '显示授权码'}
                      onClick={() => setShowPassword((prev) => !prev)}
                      className="absolute right-2.5 inline-flex size-6 cursor-pointer items-center justify-center rounded text-[#64748B] hover:bg-[#F1F5F9] hover:text-[#0F172A]"
                    >
                      {showPassword ? <EyeOff aria-hidden="true" className="size-3.5" /> : <Eye aria-hidden="true" className="size-3.5" />}
                    </button>
                  </div>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <label htmlFor="mail-from-email" className="text-xs font-medium text-[#334155]">
                    发件人邮箱
                  </label>
                  <Input
                    id="mail-from-email"
                    type="email"
                    value={fromEmail}
                    onChange={(e) => setFromEmail(e.target.value)}
                    placeholder="noreply@example.com"
                    required
                  />
                </div>
                <div className="space-y-1.5">
                  <label htmlFor="mail-from-name" className="text-xs font-medium text-[#334155]">
                    发件人显示名
                  </label>
                  <Input
                    id="mail-from-name"
                    value={fromName}
                    onChange={(e) => setFromName(e.target.value)}
                    placeholder="Universal Agent"
                  />
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-3 py-2">
                <label className="flex items-center gap-2 text-xs font-medium text-[#334155]">
                  <span>启用 TLS / SSL 加密</span>
                  <Switch checked={useTls} onCheckedChange={setUseTls} aria-label="启用 TLS 加密" />
                </label>
                <label className="flex items-center gap-2 text-xs font-medium text-[#334155]">
                  <span>加入发信池</span>
                  <Switch checked={enabled} onCheckedChange={setEnabled} aria-label="启用该发信账号" />
                </label>
              </div>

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
