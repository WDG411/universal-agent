// 统一设置中心内建面板：账号信息、外观与主题切换、版本与更新检查、隐私与条款说明。

import { useQuery } from '@tanstack/react-query';
import {
  Check,
  Laptop,
  LogOut,
  Moon,
  RefreshCw,
  ShieldCheck,
  Sun,
} from 'lucide-react';
import { toast } from 'sonner';
import { useAuthStore } from '@/features/auth/store';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { useThemeStore, type ThemeMode } from '@/shared/lib/theme';
import {
  fetchLatestFrontendVersion,
  getLoadedFrontendVersion,
  isTrackableSha,
  notifyFrontendUpdateAvailable,
} from '@/shared/lib/versionCheck';

const CARD_CLASS =
  'overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest shadow-subtle dark:bg-surface-container-low';
const CARD_HEADER_CLASS =
  'border-b border-outline-variant bg-surface-container-low/80 px-5 py-3 text-xs font-semibold tracking-wide text-on-surface-variant dark:bg-surface-container';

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
  const initial = Array.from((user?.username ?? '?').trim())[0]?.toUpperCase() ?? '?';
  const roles = user?.roles?.length ? user.roles : ['user'];
  const isAdmin = roles.includes('admin');
  const roleLabel = isAdmin ? '管理员' : '普通用户';

  return (
    <div className="space-y-4">
      <section className={CARD_CLASS}>
        <h2 className={CARD_HEADER_CLASS}>账户信息</h2>
        <div className="flex flex-wrap items-center justify-between gap-4 p-5">
          <div className="flex min-w-0 items-center gap-3.5">
            <span
              aria-hidden="true"
              className="font-headline grid size-12 shrink-0 place-items-center rounded-full bg-primary/14 text-base font-semibold text-primary"
            >
              {initial}
            </span>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="font-headline truncate text-base font-semibold text-on-surface">
                  {user?.username ?? '未知用户'}
                </h3>
                <Badge tone={isAdmin ? 'blue' : 'neutral'}>{roleLabel}</Badge>
              </div>
              <p className="mt-0.5 truncate font-mono text-xs text-on-surface-variant">
                {user?.email || '未绑定邮箱'}
              </p>
            </div>
          </div>
          <Button variant="danger" size="sm" onClick={onLogout}>
            <LogOut aria-hidden="true" className="size-3.5" />
            退出登录
          </Button>
        </div>
        <div className="grid grid-cols-1 divide-y divide-outline-variant/60 border-t border-outline-variant sm:grid-cols-2 sm:divide-x sm:divide-y-0">
          <div className="px-5 py-3.5">
            <div className="text-[11px] text-on-surface-variant">账号 ID</div>
            <div className="mt-1 font-mono text-xs font-medium tabular-nums text-on-surface">
              #{user?.id ?? '—'}
            </div>
          </div>
          <div className="px-5 py-3.5">
            <div className="text-[11px] text-on-surface-variant">角色标识</div>
            <div className="mt-1 font-mono text-xs font-medium text-on-surface">
              {roles.join(', ')}
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}

const THEME_CARDS: ReadonlyArray<{
  mode: ThemeMode;
  title: string;
  desc: string;
  icon: typeof Sun;
  previewBg: string;
  previewCard: string;
  previewAccent: string;
}> = [
  {
    mode: 'light',
    title: '浅色 · 暖羊皮纸',
    desc: '低眩光柔和暖纸面，搭配暖陶土强调色',
    icon: Sun,
    previewBg: 'bg-[#faf9f5] border-[#e6e1d8]',
    previewCard: 'bg-[#ffffff] border-[#e6e1d8]',
    previewAccent: 'bg-[#a8482a]',
  },
  {
    mode: 'dark',
    title: '深色 · 暖炭黑',
    desc: '低蓝光深炭黑表面，减轻夜间长时间阅读疲劳',
    icon: Moon,
    previewBg: 'bg-[#1b1a17] border-[#3a3832]',
    previewCard: 'bg-[#252420] border-[#3a3832]',
    previewAccent: 'bg-[#e27d5e]',
  },
  {
    mode: 'system',
    title: '跟随系统',
    desc: '自动响应操作系统浅色与深色模式切换',
    icon: Laptop,
    previewBg: 'bg-gradient-to-r from-[#faf9f5] via-[#faf9f5] to-[#1b1a17] border-outline-variant',
    previewCard: 'bg-surface-container-lowest/90 border-outline-variant',
    previewAccent: 'bg-primary',
  },
];

export function AppearanceSettingsPanel() {
  const mode = useThemeStore((s) => s.mode);
  const resolved = useThemeStore((s) => s.resolved);
  const setMode = useThemeStore((s) => s.setMode);

  return (
    <div className="space-y-4">
      <section className={CARD_CLASS}>
        <div className="flex items-center justify-between gap-2 border-b border-outline-variant bg-surface-container-low/80 px-5 py-3 dark:bg-surface-container">
          <h2 className="text-xs font-semibold tracking-wide text-on-surface-variant">主题与外观</h2>
          <span className="text-[11px] text-on-surface-variant">
            当前生效：{resolved === 'dark' ? '深色（暖炭黑）' : '浅色（暖羊皮纸）'}
          </span>
        </div>

        <div className="grid grid-cols-1 gap-3.5 p-5 sm:grid-cols-3">
          {THEME_CARDS.map((item) => {
            const Icon = item.icon;
            const active = mode === item.mode;
            return (
              <button
                key={item.mode}
                type="button"
                aria-pressed={active}
                onClick={() => setMode(item.mode)}
                className={cn(
                  'group flex cursor-pointer flex-col gap-3 rounded-2xl border p-3.5 text-left transition-all',
                  active
                    ? 'border-primary bg-primary/8 ring-1 ring-primary/25'
                    : 'border-outline-variant bg-surface-container-low/50 hover:border-outline hover:bg-surface-container',
                )}
              >
                <div className={cn('h-16 w-full overflow-hidden rounded-xl border p-2.5', item.previewBg)}>
                  <div className={cn('flex h-full flex-col justify-between rounded-lg border p-2', item.previewCard)}>
                    <div className={cn('h-1.5 w-10 rounded-full', item.previewAccent)} />
                    <div className="flex items-center gap-1.5">
                      <span className="h-1.5 w-8 rounded-full bg-outline-variant" />
                      <span className="h-1.5 w-5 rounded-full bg-outline-variant/60" />
                    </div>
                  </div>
                </div>
                <div className="flex items-start justify-between gap-2">
                  <div>
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-on-surface">
                      <Icon aria-hidden="true" className={cn('size-3.5', active ? 'text-primary' : 'text-on-surface-variant')} />
                      <span>{item.title}</span>
                    </div>
                    <p className="mt-1 text-[11px] leading-relaxed text-on-surface-variant">{item.desc}</p>
                  </div>
                  {active && (
                    <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-primary text-on-primary">
                      <Check aria-hidden="true" className="size-3 stroke-[2.5]" />
                    </span>
                  )}
                </div>
              </button>
            );
          })}
        </div>
      </section>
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
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-outline-variant bg-surface-container-low/80 px-5 py-3 dark:bg-surface-container">
          <h2 className="text-xs font-semibold tracking-wide text-on-surface-variant">版本与更新检查</h2>
          <Button size="sm" variant="outline" disabled={checking} onClick={() => void handleCheck()}>
            <RefreshCw aria-hidden="true" className={cn('size-3.5', checking && 'animate-spin')} />
            {checking ? '检查中…' : '检查更新'}
          </Button>
        </div>

        <div className="grid grid-cols-1 gap-3.5 p-5 sm:grid-cols-2">
          <div className="rounded-xl border border-outline-variant bg-surface-container-low/70 p-4 dark:bg-surface-container">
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

          <div className="rounded-xl border border-outline-variant bg-surface-container-low/70 p-4 dark:bg-surface-container">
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
        <h2 className={CARD_HEADER_CLASS}>隐私与服务说明</h2>
        <div className="space-y-4 p-5 text-sm leading-relaxed text-on-surface-variant">
          <div className="flex items-start gap-3 rounded-xl border border-outline-variant bg-surface-container-low/70 p-4 dark:bg-surface-container">
            <ShieldCheck aria-hidden="true" className="mt-0.5 size-5 shrink-0 text-primary" />
            <div>
              <h3 className="font-headline text-sm font-semibold text-on-surface">私有隔离与密钥安全</h3>
              <p className="mt-1 text-xs leading-relaxed text-on-surface-variant">
                你的会话历史、私有知识库文档与第三方 API 密钥均按账户权限严格隔离并加密落盘，仅在受控请求链路上按需解密调用。
              </p>
            </div>
          </div>
          <ul className="space-y-2 pl-4 text-xs leading-relaxed list-disc">
            <li>模型推理、语音合成与向量检索仅在显式触发时向你配置的模型平台发送必要上下文。</li>
            <li>删除历史会话、知识库或音色配置后，系统将同步清理持久化记录与关联索引。</li>
            <li>若需导出或彻底注销账号数据，请联系工作台管理员在系统控制台执行处理。</li>
          </ul>
        </div>
      </section>
    </div>
  );
}
