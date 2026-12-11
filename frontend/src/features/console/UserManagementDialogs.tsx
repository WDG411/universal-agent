// 用户管理弹窗集合：负责编辑用户信息、强制下线确认与永久删除确认，与列表容器解耦。

import { useEffect, useState } from 'react';
import { Eye, EyeOff, Lock } from 'lucide-react';
import { toast } from 'sonner';
import type { ConsoleUserItem, ConsoleUserStatus } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Select } from '@/shared/components/ui/Select';
import { cn } from '@/shared/lib/cn';
import { decryptTransportSecret, isTransportSecret } from '@/shared/lib/secretTransport';
import {
  useDeleteConsoleUser,
  useRevokeConsoleUserSessions,
  useUpdateConsoleUser,
} from './api';

export type UserModalState =
  | { kind: 'edit'; user: ConsoleUserItem }
  | { kind: 'revoke'; user: ConsoleUserItem }
  | { kind: 'delete'; user: ConsoleUserItem };

type EditFieldErrors = Partial<Record<'username' | 'email' | 'password', string>>;

const EMAIL_RE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;

const STATUS_OPTIONS = [
  { value: 'active', label: '启用' },
  { value: 'disabled', label: '禁用' },
];

function userPrimaryRole(user: ConsoleUserItem): string {
  return user.role || user.roles[0] || 'user';
}

interface UserManagementDialogsProps {
  modal: UserModalState | null;
  currentUserId?: number;
  canAssignRoles: boolean;
  roleOptions: Array<{ value: string; label: string }>;
  onClose: () => void;
}

export function UserManagementDialogs({
  modal,
  currentUserId,
  canAssignRoles,
  roleOptions,
  onClose,
}: UserManagementDialogsProps) {
  const updateUserMutation = useUpdateConsoleUser();
  const revokeMutation = useRevokeConsoleUserSessions();
  const deleteMutation = useDeleteConsoleUser();

  const [prevUserKey, setPrevUserKey] = useState<string | null>(null);
  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [initialPassword, setInitialPassword] = useState('');
  const [password, setPassword] = useState('');
  const [decrypting, setDecrypting] = useState(false);
  const [decryptError, setDecryptError] = useState<string | null>(null);
  const [showPassword, setShowPassword] = useState(false);
  const [roleCode, setRoleCode] = useState('user');
  const [status, setStatus] = useState<ConsoleUserStatus>('active');
  const [fieldErrors, setFieldErrors] = useState<EditFieldErrors>({});

  const rawEditPassword = modal?.kind === 'edit' ? (modal.user.password ?? null) : null;
  const currentEditKey = modal?.kind === 'edit'
    ? `${modal.user.id}:${modal.user.username}:${modal.user.email}:${modal.user.status}:${rawEditPassword ?? ''}`
    : null;
  if (currentEditKey !== prevUserKey) {
    setPrevUserKey(currentEditKey);
    if (modal?.kind === 'edit') {
      const needsDecrypt = Boolean(rawEditPassword && isTransportSecret(rawEditPassword));
      const plain = rawEditPassword && !needsDecrypt ? rawEditPassword : '';
      setUsername(modal.user.username);
      setEmail(modal.user.email);
      setInitialPassword(plain);
      setPassword(plain);
      setDecrypting(needsDecrypt);
      setDecryptError(null);
      setShowPassword(false);
      setRoleCode(userPrimaryRole(modal.user));
      setStatus(modal.user.status);
      setFieldErrors({});
    } else {
      // 关闭或切换至非编辑弹窗时立即清理明文密码态，防止滞留组件内存。
      setInitialPassword('');
      setPassword('');
      setDecrypting(false);
      setDecryptError(null);
      setShowPassword(false);
      setFieldErrors({});
    }
  }

  useEffect(() => {
    if (modal?.kind !== 'edit' || !rawEditPassword || !isTransportSecret(rawEditPassword)) {
      return undefined;
    }
    let cancelled = false;
    void decryptTransportSecret(rawEditPassword).then((result) => {
      if (cancelled) return;
      if (result.ok) {
        const plain = result.value ?? '';
        setInitialPassword(plain);
        setPassword(plain);
        setDecryptError(null);
      } else {
        setInitialPassword('');
        setPassword('');
        setDecryptError(result.reason);
      }
      setDecrypting(false);
    });
    return () => {
      cancelled = true;
    };
  }, [modal?.kind, rawEditPassword]);

  const busy = updateUserMutation.isPending || revokeMutation.isPending || deleteMutation.isPending;
  const secretBlocked = decrypting || Boolean(decryptError);

  function handleEditSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (modal?.kind !== 'edit' || secretBlocked) return;

    const trimmedName = username.trim();
    const trimmedEmail = email.trim().toLowerCase();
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
          onClose();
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
          onClose();
          toast.success(
            revoked_sessions > 0
              ? `已强制下线 ${user.username}（撤销 ${revoked_sessions} 个会话）`
              : `${user.username} 当前无活跃会话`,
          );
        },
        onError: (err) => {
          toast.error(getErrorMessage(err, '强制下线失败'));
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
          onClose();
          toast.success(`已永久删除用户 ${user.username}`);
        },
        onError: (err) => {
          toast.error(getErrorMessage(err, '删除用户失败'));
        },
      },
    );
  }

  const editingSelf = modal?.kind === 'edit' && modal.user.id === currentUserId;
  const selfAdminLocked = editingSelf && userPrimaryRole(modal.user) === 'admin';

  return (
    <DialogRoot open={Boolean(modal)} onOpenChange={(open) => !open && !busy && onClose()}>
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
                  disabled={secretBlocked}
                  aria-invalid={Boolean(fieldErrors.password || decryptError)}
                  onChange={(e) => {
                    setPassword(e.target.value);
                    if (fieldErrors.password) {
                      setFieldErrors((prev) => ({ ...prev, password: undefined }));
                    }
                  }}
                  placeholder={decrypting ? '正在解密登录密码…' : '请输入登录密码'}
                  autoComplete="new-password"
                  maxLength={128}
                  className={cn('pr-9', (fieldErrors.password || decryptError) && 'border-[#DC2626] focus:border-[#DC2626]')}
                />
                <button
                  type="button"
                  disabled={secretBlocked}
                  aria-label={showPassword ? '隐藏密码' : '显示密码'}
                  onClick={() => setShowPassword((prev) => !prev)}
                  className="absolute right-2.5 inline-flex size-6 cursor-pointer items-center justify-center rounded text-[#64748B] transition-colors hover:bg-[#F1F5F9] hover:text-[#0F172A] disabled:cursor-not-allowed disabled:opacity-40"
                >
                  {showPassword ? (
                    <EyeOff aria-hidden="true" className="size-3.5" />
                  ) : (
                    <Eye aria-hidden="true" className="size-3.5" />
                  )}
                </button>
              </div>
              {decryptError && (
                <p role="alert" className="text-xs text-[#DC2626]">{decryptError}</p>
              )}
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
              <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
                取消
              </Button>
              <Button type="submit" disabled={busy || secretBlocked}>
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
            <Button variant="ghost" disabled={busy} onClick={onClose}>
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
            <Button variant="ghost" disabled={busy} onClick={onClose}>
              取消
            </Button>
            <Button variant="danger" disabled={busy} onClick={handleConfirmDelete}>
              {busy ? '删除中…' : '确认删除'}
            </Button>
          </div>
        </DialogContent>
      ) : null}
    </DialogRoot>
  );
}
