// 发信邮箱池管理弹窗集合：新建/编辑 SMTP 配置（支持按需解密密码回显）、连通性测试与删除确认。

import { useState } from 'react';
import { Eye, EyeOff } from 'lucide-react';
import { toast } from 'sonner';
import type { MailAccountItem } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Switch } from '@/shared/components/ui/Switch';
import { useTransportSecretField } from '@/shared/hooks/useTransportSecretField';
import {
  useCreateMailAccount,
  useDeleteMailAccount,
  useTestMailAccount,
  useUpdateMailAccount,
} from './api';

export type MailEditorState =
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

interface MailAccountDialogsProps {
  editor: MailEditorState | null;
  defaultTestEmail?: string;
  onClose: () => void;
}

export function MailAccountDialogs({ editor, defaultTestEmail = '', onClose }: MailAccountDialogsProps) {
  const createMutation = useCreateMailAccount();
  const updateMutation = useUpdateMailAccount();
  const deleteMutation = useDeleteMailAccount();
  const testMutation = useTestMailAccount();

  const busy =
    createMutation.isPending ||
    updateMutation.isPending ||
    deleteMutation.isPending ||
    testMutation.isPending;

  const isEdit = editor?.kind === 'edit';
  const editItem = isEdit ? editor.item : null;

  const [name, setName] = useState(editItem?.name ?? '');
  const [smtpHost, setSmtpHost] = useState(editItem?.smtp_host ?? 'smtp.qq.com');
  const [smtpPort, setSmtpPort] = useState(String(editItem?.smtp_port ?? 465));
  const [useTls, setUseTls] = useState(editItem?.use_tls ?? true);
  const [username, setUsername] = useState(editItem?.username ?? '');
  const passwordField = useTransportSecretField(editItem?.password, { enabled: isEdit });
  const [fromEmail, setFromEmail] = useState(editItem?.from_email ?? '');
  const [fromName, setFromName] = useState(editItem?.from_name ?? 'Universal Agent');
  const [priority, setPriority] = useState(String(editItem?.priority ?? 100));
  const [enabled, setEnabled] = useState(editItem?.enabled ?? true);
  const [testRecipient, setTestRecipient] = useState(defaultTestEmail);

  const secretBlocked = isEdit && passwordField.blocked;

  function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (secretBlocked) return;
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
      if (!passwordField.value.trim()) {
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
          password: passwordField.value,
          from_email: fromEmail.trim().toLowerCase(),
          from_name: fromName.trim() || 'Universal Agent',
          enabled,
          priority: prioNum,
        },
        {
          onSuccess: () => {
            onClose();
            toast.success(`已添加发信邮箱「${name.trim()}」`);
          },
          onError: (err) => {
            toast.error(getErrorMessage(err, '添加发信邮箱失败'));
          },
        },
      );
      return;
    }

    if (editor?.kind === 'edit') {
      const nextPassword = passwordField.isDirty ? (passwordField.value || null) : null;
      updateMutation.mutate(
        {
          id: editor.item.id,
          name: name.trim(),
          smtp_host: smtpHost.trim(),
          smtp_port: portNum,
          use_tls: useTls,
          username: username.trim(),
          password: nextPassword,
          from_email: fromEmail.trim().toLowerCase(),
          from_name: fromName.trim() || 'Universal Agent',
          enabled,
          priority: prioNum,
        },
        {
          onSuccess: () => {
            onClose();
            toast.success(`已保存发信邮箱「${name.trim()}」`);
          },
          onError: (err) => {
            toast.error(getErrorMessage(err, '更新发信邮箱失败'));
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
          onClose();
          toast.success(`测试邮件已发送至 ${testRecipient.trim()}`);
        },
        onError: (err) => {
          toast.error(getErrorMessage(err, '测试邮件发送失败'));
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
          onClose();
          toast.success(`已删除发信邮箱「${editor.item.name}」`);
        },
        onError: (err) => {
          toast.error(getErrorMessage(err, '删除发信邮箱失败'));
        },
      },
    );
  }

  return (
    <DialogRoot open={Boolean(editor)} onOpenChange={(open) => !open && !busy && onClose()}>
      {editor?.kind === 'delete' ? (
        <DialogContent
          title={`删除发信邮箱「${editor.item.name}」？`}
          description="删除后将无法恢复，请确保邮箱池中至少保留一个可用的发信账号"
          className="max-w-md"
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="ghost" disabled={busy} onClick={onClose}>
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
          description={`使用 ${editor.item.from_email}（${editor.item.smtp_host}:${editor.item.smtp_port}）发送一封测试邮件`}
          className="max-w-md"
        >
          <form className="space-y-4" onSubmit={handleSendTest}>
            <div className="space-y-1.5">
              <label htmlFor="mail-test-to" className="text-xs font-medium text-on-surface">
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
              <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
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
          description="邮箱池按优先级顺序发信，单个账号发送失败时自动切换至下一个启用账号"
          className="max-w-lg"
        >
          <form className="space-y-3.5" onSubmit={handleSubmit}>
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-[11px] font-medium text-on-surface-variant">快捷预设：</span>
              {SMTP_PRESETS.map((preset) => (
                <button
                  key={preset.label}
                  type="button"
                  onClick={() => {
                    setSmtpHost(preset.host);
                    setSmtpPort(String(preset.port));
                    setUseTls(preset.useTls);
                  }}
                  className="cursor-pointer rounded-full border border-outline-variant bg-surface-container-low px-2.5 py-0.5 text-[11px] font-medium text-on-surface-variant transition-colors hover:border-primary hover:bg-primary/10 hover:text-primary"
                >
                  {preset.label}
                </button>
              ))}
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <label htmlFor="mail-name" className="text-xs font-medium text-on-surface">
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
                <label htmlFor="mail-priority" className="text-xs font-medium text-on-surface">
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
                <label htmlFor="mail-host" className="text-xs font-medium text-on-surface">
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
                <label htmlFor="mail-port" className="text-xs font-medium text-on-surface">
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
                <label htmlFor="mail-user" className="text-xs font-medium text-on-surface">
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
                <label htmlFor="mail-pass" className="text-xs font-medium text-on-surface">
                  SMTP 授权码 / 密码
                </label>
                <div className="relative flex items-center">
                  <Input
                    id="mail-pass"
                    type={passwordField.revealed ? 'text' : 'password'}
                    value={passwordField.value}
                    disabled={secretBlocked}
                    onChange={(e) => passwordField.setValue(e.target.value)}
                    placeholder={passwordField.decrypting ? '正在解密授权码…' : '输入邮箱授权码 / 密码'}
                    autoComplete="new-password"
                    required={editor.kind === 'create'}
                    className="pr-9"
                  />
                  <button
                    type="button"
                    disabled={secretBlocked}
                    aria-label={passwordField.revealed ? '隐藏授权码' : '显示授权码'}
                    onClick={passwordField.toggleReveal}
                    className="absolute right-2.5 inline-flex size-6 cursor-pointer items-center justify-center rounded-full text-on-surface-variant hover:bg-surface-container hover:text-on-surface disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    {passwordField.revealed ? <EyeOff aria-hidden="true" className="size-3.5" /> : <Eye aria-hidden="true" className="size-3.5" />}
                  </button>
                </div>
                {passwordField.decryptError && (
                  <p role="alert" className="text-xs text-error">{passwordField.decryptError}</p>
                )}
              </div>
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <label htmlFor="mail-from-email" className="text-xs font-medium text-on-surface">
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
                <label htmlFor="mail-from-name" className="text-xs font-medium text-on-surface">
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

            <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-outline-variant bg-surface-container-low px-3 py-2 dark:bg-surface-container">
              <label className="flex items-center gap-2 text-xs font-medium text-on-surface">
                <span>启用 TLS / SSL 加密</span>
                <Switch checked={useTls} onCheckedChange={setUseTls} aria-label="启用 TLS 加密" />
              </label>
              <label className="flex items-center gap-2 text-xs font-medium text-on-surface">
                <span>加入发信池</span>
                <Switch checked={enabled} onCheckedChange={setEnabled} aria-label="启用该发信账号" />
              </label>
            </div>

            <div className="flex justify-end gap-2 pt-1">
              <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
                取消
              </Button>
              <Button type="submit" disabled={busy || secretBlocked}>
                {busy ? '保存中…' : '保存'}
              </Button>
            </div>
          </form>
        </DialogContent>
      ) : null}
    </DialogRoot>
  );
}
