// 统一设置中心内建面板（对齐 Stitch Web — 设置规范）：账号与服务、语言与外观、检查更新、隐私政策与服务条款。

import { useState, type FormEvent } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  Check,
  Laptop,
  Lock,
  Mail,
  MonitorSmartphone,
  Moon,
  RefreshCw,
  ShieldCheck,
  Sun,
} from 'lucide-react';
import { toast } from 'sonner';
import { changeUserPassword, updateUserProfile } from '@/features/auth/api';
import { useAuthStore } from '@/features/auth/store';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import { useThemeStore, type ThemeMode } from '@/shared/lib/theme';
import {
  fetchLatestFrontendVersion,
  getLoadedFrontendVersion,
  isTrackableSha,
  notifyFrontendUpdateAvailable,
} from '@/shared/lib/versionCheck';

const CARD_CLASS =
  'overflow-hidden rounded-[20px] border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low';
const CARD_HEADER_CLASS =
  'border-b border-outline-variant bg-surface-container-low/80 px-6 py-3 text-xs font-semibold tracking-wide text-on-surface-variant dark:bg-surface-container';

interface HealthPayload {
  status: string;
  git_sha?: string | null;
  deployed_at?: string | null;
}

function shortSha(sha: string | null | undefined): string {
  if (!sha) return '本地开发';
  return sha.length > 10 ? sha.slice(0, 7) : sha;
}

function formatIsoTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(date);
}

export function AccountSettingsPanel({ onLogout }: { onLogout: () => void }) {
  const user = useAuthStore((s) => s.user);
  const updateUser = useAuthStore((s) => s.updateUser);
  const initial = Array.from((user?.username ?? '?').trim())[0]?.toUpperCase() ?? '?';
  const roles = user?.roles?.length ? user.roles : ['user'];
  const isAdmin = roles.includes('admin');
  const roleLabel = isAdmin ? '超级管理员' : '普通用户';

  const [editOpen, setEditOpen] = useState(false);
  const [nextName, setNextName] = useState('');
  const [savingProfile, setSavingProfile] = useState(false);

  const [pwdOpen, setPwdOpen] = useState(false);
  const [oldPassword, setOldPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [changingPwd, setChangingPwd] = useState(false);

  function openEditDialog() {
    setNextName(user?.username ?? '');
    setEditOpen(true);
  }

  async function handleSaveProfile(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = nextName.trim();
    if (trimmed.length < 2) {
      toast.error('用户名长度至少为 2 个字符');
      return;
    }
    setSavingProfile(true);
    try {
      const updated = await updateUserProfile(trimmed);
      updateUser({ username: updated.username || trimmed });
      toast.success('资料已更新');
      setEditOpen(false);
    } catch (error) {
      toast.error(error instanceof ApiError ? error.message : '更新资料失败');
    } finally {
      setSavingProfile(false);
    }
  }

  function openPasswordDialog() {
    setOldPassword('');
    setNewPassword('');
    setConfirmPassword('');
    setPwdOpen(true);
  }

  async function handleChangePassword(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!oldPassword) {
      toast.error('请输入当前登录密码');
      return;
    }
    if (newPassword.length < 8) {
      toast.error('新密码长度至少为 8 位');
      return;
    }
    if (newPassword !== confirmPassword) {
      toast.error('两次输入的新密码不一致');
      return;
    }
    setChangingPwd(true);
    try {
      await changeUserPassword(oldPassword, newPassword);
      setPwdOpen(false);
      toast.success('密码已修改，请使用新密码重新登录');
      onLogout();
    } catch (error) {
      toast.error(error instanceof ApiError ? error.message : '修改密码失败');
    } finally {
      setChangingPwd(false);
    }
  }

  return (
    <div className="flex flex-col gap-6">
      {/* 个人资料摘要卡 */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-[20px] border border-outline-variant bg-surface-container-lowest p-6 dark:bg-surface-container-low">
        <div className="flex min-w-0 items-center gap-4">
          <span
            aria-hidden="true"
            className="font-headline inline-flex size-14 shrink-0 items-center justify-center rounded-full bg-primary text-[20px] leading-[26px] font-semibold text-on-primary"
          >
            {initial}
          </span>
          <div className="flex min-w-0 flex-col gap-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-headline truncate text-[18px] leading-[24px] font-semibold text-on-surface">
                {user?.username ?? '未知用户'}
              </h2>
              <span className="inline-flex items-center rounded-full bg-secondary-container px-2.5 py-0.5 text-[11px] leading-[14px] font-medium tracking-[0.3px] text-primary">
                {roleLabel}
              </span>
            </div>
            <p className="truncate font-mono text-[11px] leading-[16px] font-medium text-on-surface-variant">
              {user?.email || '未绑定邮箱'}
            </p>
          </div>
        </div>
        <button
          type="button"
          onClick={openEditDialog}
          className="cursor-pointer rounded-full border border-outline-variant px-4 py-1.5 text-[12px] leading-[16px] font-medium text-on-surface transition-colors hover:bg-surface-container"
        >
          编辑资料
        </button>
      </div>

      {/* 账号与安全 */}
      <div className="flex flex-col gap-1.5">
        <h3 className="px-2 text-[11px] leading-[14px] font-medium tracking-[0.3px] text-on-surface-variant">
          账号与安全
        </h3>
        <div className="divide-y divide-outline-variant/50 overflow-hidden rounded-[20px] border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low">
          <div className="flex items-center justify-between gap-4 px-6 py-3.5">
            <div className="flex items-center gap-3">
              <Mail aria-hidden="true" className="size-4.5 text-on-surface" />
              <span className="text-[15px] leading-[24px] text-on-surface">绑定邮箱</span>
            </div>
            <span className="font-mono text-[11px] leading-[16px] font-medium text-on-surface-variant">
              {user?.email || '未绑定邮箱'}
            </span>
          </div>

          <div className="flex items-center justify-between gap-4 px-6 py-3.5">
            <div className="flex items-center gap-3">
              <Lock aria-hidden="true" className="size-4.5 text-on-surface" />
              <span className="text-[15px] leading-[24px] text-on-surface">登录密码</span>
            </div>
            <button
              type="button"
              onClick={openPasswordDialog}
              className="cursor-pointer text-[12px] leading-[16px] font-medium text-primary hover:underline"
            >
              修改密码
            </button>
          </div>

          <div className="flex items-center justify-between gap-4 px-6 py-3.5">
            <div className="flex items-center gap-3">
              <MonitorSmartphone aria-hidden="true" className="size-4.5 text-on-surface" />
              <span className="text-[15px] leading-[24px] text-on-surface">账号编号与会话</span>
            </div>
            <span className="font-mono text-[11px] leading-[16px] font-medium tabular-nums text-on-surface-variant">
              #{user?.id ?? '—'} · Web 当前在线
            </span>
          </div>
        </div>
      </div>

      {/* 退出当前账号 */}
      <div>
        <button
          type="button"
          onClick={onLogout}
          className="w-full cursor-pointer rounded-[20px] border border-outline-variant bg-surface-container-lowest py-3 text-[14px] leading-[20px] font-semibold text-error transition-colors hover:bg-error-container/30 dark:bg-surface-container-low"
        >
          退出当前账号
        </button>
      </div>

      {/* 编辑资料弹窗 */}
      <DialogRoot open={editOpen} onOpenChange={(open) => !savingProfile && setEditOpen(open)}>
        <DialogContent title="编辑个人资料" description="修改在工作台与会话中显示的用户名" className="max-w-md">
          <form onSubmit={(e) => void handleSaveProfile(e)} className="space-y-4">
            <div className="space-y-1.5">
              <label htmlFor="profile-display-name" className="text-xs font-medium text-on-surface">
                用户名
              </label>
              <Input
                id="profile-display-name"
                value={nextName}
                onChange={(e) => setNextName(e.target.value)}
                placeholder="输入新的用户名"
                autoFocus
              />
            </div>
            <div className="flex justify-end gap-2 pt-1">
              <Button type="button" variant="ghost" size="sm" disabled={savingProfile} onClick={() => setEditOpen(false)}>
                取消
              </Button>
              <Button type="submit" size="sm" disabled={savingProfile}>
                {savingProfile ? '保存中…' : '保存修改'}
              </Button>
            </div>
          </form>
        </DialogContent>
      </DialogRoot>

      {/* 修改密码弹窗 */}
      <DialogRoot open={pwdOpen} onOpenChange={(open) => !changingPwd && setPwdOpen(open)}>
        <DialogContent title="修改登录密码" description="新密码至少 8 位；修改成功后将自动退出当前登录态" className="max-w-md">
          <form onSubmit={(e) => void handleChangePassword(e)} className="space-y-3.5">
            <div className="space-y-1.5">
              <label htmlFor="pwd-old" className="text-xs font-medium text-on-surface">
                当前密码
              </label>
              <Input
                id="pwd-old"
                type="password"
                autoComplete="current-password"
                value={oldPassword}
                onChange={(e) => setOldPassword(e.target.value)}
                placeholder="输入当前登录密码"
                autoFocus
              />
            </div>
            <div className="space-y-1.5">
              <label htmlFor="pwd-new" className="text-xs font-medium text-on-surface">
                新密码
              </label>
              <Input
                id="pwd-new"
                type="password"
                autoComplete="new-password"
                value={newPassword}
                onChange={(e) => setNewPassword(e.target.value)}
                placeholder="至少 8 位字符"
              />
            </div>
            <div className="space-y-1.5">
              <label htmlFor="pwd-confirm" className="text-xs font-medium text-on-surface">
                确认新密码
              </label>
              <Input
                id="pwd-confirm"
                type="password"
                autoComplete="new-password"
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
                placeholder="再次输入新密码"
              />
            </div>
            <div className="flex justify-end gap-2 pt-1">
              <Button type="button" variant="ghost" size="sm" disabled={changingPwd} onClick={() => setPwdOpen(false)}>
                取消
              </Button>
              <Button type="submit" size="sm" disabled={changingPwd}>
                {changingPwd ? '提交中…' : '确认修改'}
              </Button>
            </div>
          </form>
        </DialogContent>
      </DialogRoot>
    </div>
  );
}

const THEME_MODES: ReadonlyArray<{
  mode: ThemeMode;
  label: string;
  icon: typeof Sun;
}> = [
  { mode: 'system', label: '跟随系统', icon: Laptop },
  { mode: 'light', label: '浅色 · 暖羊皮纸', icon: Sun },
  { mode: 'dark', label: '深色 · 暖炭黑', icon: Moon },
];

const ACCENT_SWATCHES: ReadonlyArray<{
  label: string;
  dotClass: string;
  active?: boolean;
}> = [
  { label: '赤陶', dotClass: 'bg-primary', active: true },
  { label: '古铜', dotClass: 'bg-success' },
  { label: '琥珀', dotClass: 'bg-warning' },
  { label: '炭灰', dotClass: 'bg-secondary' },
];

export function AppearanceSettingsPanel() {
  const mode = useThemeStore((s) => s.mode);
  const resolved = useThemeStore((s) => s.resolved);
  const setMode = useThemeStore((s) => s.setMode);

  return (
    <div className="flex flex-col gap-6">
      {/* 界面语言 */}
      <div className="flex flex-col gap-1.5">
        <h2 className="px-2 text-[11px] leading-[14px] font-medium tracking-[0.3px] text-on-surface-variant">
          界面语言
        </h2>
        <div className="divide-y divide-outline-variant/50 overflow-hidden rounded-[20px] border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low">
          <div className="flex items-center justify-between px-6 py-3.5">
            <span className="text-[15px] leading-[24px] text-on-surface">中文 (简体中文)</span>
            <Check aria-hidden="true" className="size-4.5 text-primary" />
          </div>
        </div>
      </div>

      {/* 主题模式与主强调色 */}
      <div className="flex flex-col gap-1.5">
        <div className="flex items-center justify-between px-2">
          <h2 className="text-[11px] leading-[14px] font-medium tracking-[0.3px] text-on-surface-variant">
            主题模式与主强调色
          </h2>
          <span className="text-[11px] text-on-surface-variant">
            当前生效：{resolved === 'dark' ? '深色 · 暖炭黑' : '浅色 · 暖羊皮纸'}
          </span>
        </div>

        <div className="flex flex-col gap-4 rounded-[20px] border border-outline-variant bg-surface-container-lowest p-6 dark:bg-surface-container-low">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3" role="group" aria-label="主题模式">
            {THEME_MODES.map((item) => {
              const Icon = item.icon;
              const active = mode === item.mode;
              return (
                <button
                  key={item.mode}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setMode(item.mode)}
                  className={cn(
                    'flex cursor-pointer flex-col items-center justify-center gap-2 rounded-[20px] border py-4 transition-colors',
                    active
                      ? 'border-primary bg-secondary-container text-primary'
                      : 'border-outline-variant bg-surface-container-low text-on-surface-variant hover:bg-surface-container dark:bg-surface-container',
                  )}
                >
                  <Icon aria-hidden="true" className="size-5" />
                  <span className="text-[12px] leading-[16px] font-medium">{item.label}</span>
                </button>
              );
            })}
          </div>

          <div className="flex flex-col gap-2 border-t border-outline-variant/60 pt-4">
            <span className="text-[12px] leading-[16px] font-medium text-on-surface">主强调色</span>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              {ACCENT_SWATCHES.map((swatch) => (
                <div
                  key={swatch.label}
                  className={cn(
                    'flex items-center gap-2 rounded-[16px] border px-3 py-2',
                    swatch.active
                      ? 'border-primary bg-secondary-container text-primary'
                      : 'border-outline-variant bg-surface-container-low text-on-surface-variant dark:bg-surface-container',
                  )}
                >
                  <span className={cn('size-4 shrink-0 rounded-full', swatch.dotClass)} />
                  <span className="text-[12px] leading-[16px] font-medium">{swatch.label}</span>
                </div>
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export function UpdateSettingsPanel() {
  const loaded = getLoadedFrontendVersion();
  const healthQuery = useQuery<HealthPayload>({
    queryKey: ['settings', 'system-health'],
    queryFn: async () => {
      const res = await fetch('/health', { cache: 'no-store' });
      if (!res.ok) throw new Error(`健康检查失败（HTTP ${res.status}）`);
      return (await res.json()) as HealthPayload;
    },
    staleTime: 0,
    refetchOnWindowFocus: false,
  });
  const frontendQuery = useQuery({
    queryKey: ['settings', 'frontend-version'],
    queryFn: fetchLatestFrontendVersion,
    staleTime: 0,
    refetchOnWindowFocus: false,
  });

  const checking = healthQuery.isFetching || frontendQuery.isFetching;
  const remoteFrontendSha = frontendQuery.data?.git_sha ?? loaded.git_sha;
  const remoteFrontendAt = frontendQuery.data?.deployed_at ?? loaded.deployed_at;
  const hasUpdate = Boolean(
    isTrackableSha(loaded.git_sha) && isTrackableSha(remoteFrontendSha) && loaded.git_sha !== remoteFrontendSha,
  );

  async function handleCheck() {
    const [backendRes, frontRes] = await Promise.all([
      healthQuery.refetch(),
      frontendQuery.refetch(),
    ]);
    if (backendRes.isError) {
      toast.error(backendRes.error instanceof Error ? backendRes.error.message : '后端健康检查失败');
      return;
    }
    if (frontRes.isError) {
      toast.error(frontRes.error instanceof Error ? frontRes.error.message : '前端版本检查失败');
      return;
    }
    const nextSha = frontRes.data?.git_sha;
    if (isTrackableSha(loaded.git_sha) && isTrackableSha(nextSha) && loaded.git_sha !== nextSha) {
      notifyFrontendUpdateAvailable(nextSha);
      return;
    }
    toast.success('当前已是最新版本');
  }

  return (
    <div className="space-y-4">
      <section className={CARD_CLASS}>
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-outline-variant bg-surface-container-low/80 px-6 py-3.5 dark:bg-surface-container">
          <h2 className="text-xs font-semibold tracking-wide text-on-surface-variant">版本与更新检查</h2>
          <Button size="sm" variant="outline" disabled={checking} onClick={() => void handleCheck()}>
            <RefreshCw aria-hidden="true" className={cn('size-3.5', checking && 'animate-spin')} />
            {checking ? '检查中…' : '检查更新'}
          </Button>
        </div>

        <div className="grid grid-cols-1 gap-3.5 p-6 sm:grid-cols-2">
          <div className="rounded-[16px] border border-outline-variant bg-surface-container-low/70 p-4 dark:bg-surface-container">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-medium text-on-surface-variant">Web 前端版本</span>
              <span className="rounded-md bg-surface-container-lowest px-2 py-0.5 font-mono text-xs font-semibold text-primary ring-1 ring-outline-variant dark:bg-surface-container-high">
                {shortSha(loaded.git_sha)}
              </span>
            </div>
            <p className="mt-2 font-mono text-[11px] tabular-nums text-on-surface-variant">
              构建时间：{formatIsoTime(remoteFrontendAt)}
            </p>
            {hasUpdate && (
              <div className="mt-3 flex items-center justify-between rounded-lg border border-warning/30 bg-warning/10 px-2.5 py-1.5 text-xs text-on-surface">
                <span>发现新版本 {shortSha(remoteFrontendSha)}</span>
                <button
                  type="button"
                  onClick={() => window.location.reload()}
                  className="cursor-pointer font-semibold text-primary hover:underline"
                >
                  立即刷新
                </button>
              </div>
            )}
          </div>

          <div className="rounded-[16px] border border-outline-variant bg-surface-container-low/70 p-4 dark:bg-surface-container">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-medium text-on-surface-variant">后端服务版本</span>
              <span className="rounded-md bg-surface-container-lowest px-2 py-0.5 font-mono text-xs font-semibold text-primary ring-1 ring-outline-variant dark:bg-surface-container-high">
                {healthQuery.isPending ? '…' : shortSha(healthQuery.data?.git_sha)}
              </span>
            </div>
            <p className="mt-2 font-mono text-[11px] tabular-nums text-on-surface-variant">
              上线时间：{healthQuery.isPending ? '…' : formatIsoTime(healthQuery.data?.deployed_at)}
            </p>
          </div>
        </div>
      </section>
    </div>
  );
}

export function LegalSettingsPanel() {
  return (
    <div className="space-y-4">
      <section className={CARD_CLASS}>
        <h2 className={CARD_HEADER_CLASS}>隐私政策与服务条款</h2>
        <div className="space-y-4 p-6 text-sm leading-relaxed text-on-surface-variant">
          <div className="flex items-start gap-3 rounded-[16px] border border-outline-variant bg-surface-container-low/70 p-4 dark:bg-surface-container">
            <ShieldCheck aria-hidden="true" className="mt-0.5 size-5 shrink-0 text-primary" />
            <div>
              <h3 className="font-headline text-sm font-semibold text-on-surface">私有隔离与密钥安全</h3>
              <p className="mt-1 text-xs leading-relaxed text-on-surface-variant">
                你的会话历史、私有知识库文档与第三方 API 密钥均按账户权限严格隔离并加密落盘，仅在受控请求链路上按需解密调用。
              </p>
            </div>
          </div>
          <ul className="list-disc space-y-2 pl-4 text-xs leading-relaxed">
            <li>模型推理、语音合成与向量检索仅在显式触发时向你配置的模型平台发送必要上下文。</li>
            <li>删除历史会话、知识库或音色配置后，系统将同步清理持久化记录与关联索引。</li>
            <li>若需导出或彻底注销账号数据，请联系工作台管理员在系统控制台执行处理。</li>
          </ul>
        </div>
      </section>
    </div>
  );
}
