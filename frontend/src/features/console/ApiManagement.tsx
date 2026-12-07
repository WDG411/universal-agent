import { useQuery } from '@tanstack/react-query';
import { Activity, Plug, RefreshCw } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ManagedApiItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import { useConsoleApis, useToggleConsoleApi } from './api';

interface HealthCheckPayload {
  status: string;
  git_sha?: string | null;
  deployed_at?: string | null;
}

interface FrontendVersionPayload {
  git_sha: string | null;
  deployed_at: string | null;
}

function readMetaContent(doc: Document, name: string): string | null {
  const content = doc.querySelector(`meta[name="${name}"]`)?.getAttribute('content')?.trim();
  return content || null;
}

function shortSha(sha: string | null | undefined): string {
  if (!sha) return '未注入';
  return sha.length > 10 ? sha.slice(0, 7) : sha;
}

function formatDeployedAt(iso: string | null | undefined): string {
  if (!iso) return '—';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  }).format(date);
}

async function fetchSystemHealth(): Promise<HealthCheckPayload> {
  const response = await fetch('/health', { cache: 'no-store' });
  if (!response.ok) {
    throw new Error(`健康检查失败（HTTP ${response.status}）`);
  }
  return (await response.json()) as HealthCheckPayload;
}

async function fetchLatestFrontendVersion(): Promise<FrontendVersionPayload> {
  const response = await fetch('/', { cache: 'no-store' });
  if (!response.ok) {
    throw new Error(`前端版本检查失败（HTTP ${response.status}）`);
  }
  const html = await response.text();
  const parsed = new DOMParser().parseFromString(html, 'text/html');
  return {
    git_sha: readMetaContent(parsed, 'app-git-sha'),
    deployed_at: readMetaContent(parsed, 'app-deployed-at'),
  };
}

function SystemVersionCheckCard() {
  const localFrontendSha = typeof document !== 'undefined' ? readMetaContent(document, 'app-git-sha') : null;
  const localFrontendDeployedAt = typeof document !== 'undefined' ? readMetaContent(document, 'app-deployed-at') : null;

  const healthQuery = useQuery({
    queryKey: ['system', 'health'],
    queryFn: fetchSystemHealth,
    staleTime: 0,
    refetchOnWindowFocus: false,
  });

  const frontendVersionQuery = useQuery({
    queryKey: ['system', 'frontend-version'],
    queryFn: fetchLatestFrontendVersion,
    staleTime: 0,
    refetchOnWindowFocus: false,
  });

  const healthy = healthQuery.data?.status === 'ok' && !healthQuery.isError;
  const backendSha = healthQuery.data?.git_sha ?? null;
  const backendDeployedAt = healthQuery.data?.deployed_at ?? null;
  const remoteFrontendSha = frontendVersionQuery.data?.git_sha ?? localFrontendSha;
  const remoteFrontendDeployedAt = frontendVersionQuery.data?.deployed_at ?? localFrontendDeployedAt;
  const hasFrontendUpdate = Boolean(
    localFrontendSha && remoteFrontendSha && localFrontendSha !== remoteFrontendSha,
  );
  const checking = healthQuery.isFetching || frontendVersionQuery.isFetching;

  async function handleRefresh() {
    const [backendResult, frontendResult] = await Promise.all([
      healthQuery.refetch(),
      frontendVersionQuery.refetch(),
    ]);
    if (backendResult.isError) {
      toast.error(backendResult.error instanceof Error ? backendResult.error.message : '后端健康检查失败');
      return;
    }
    if (frontendResult.isError) {
      toast.error(frontendResult.error instanceof Error ? frontendResult.error.message : '前端版本检查失败');
      return;
    }
    const nextBackendSha = backendResult.data?.git_sha;
    const nextFrontendSha = frontendResult.data?.git_sha;
    const frontendOutdated = Boolean(
      localFrontendSha && nextFrontendSha && localFrontendSha !== nextFrontendSha,
    );
    const parts: string[] = [];
    if (nextBackendSha) parts.push(`后端 ${shortSha(nextBackendSha)}`);
    if (nextFrontendSha) {
      parts.push(
        frontendOutdated
          ? `前端有新版本 ${shortSha(nextFrontendSha)}`
          : `前端 ${shortSha(nextFrontendSha)}`,
      );
    }
    toast.success(parts.length ? `检查通过 · ${parts.join(' / ')}` : '检查通过');
  }

  return (
    <section className="rounded-xl border border-[#E2E8F0] bg-white p-5 shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <span
            className={cn(
              'flex size-9 shrink-0 items-center justify-center rounded-lg',
              healthy ? 'bg-[#DBEAFE] text-[#1D4ED8]' : 'bg-[#FEE2E2] text-[#DC2626]',
            )}
          >
            <Activity aria-hidden="true" className="size-4" />
          </span>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-headline text-[15px] font-semibold text-[#0F172A]">系统版本与健康检查</h2>
              <span className="rounded bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] font-medium text-[#475569]">
                GET /health
              </span>
              <span
                className={cn(
                  'inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium',
                  healthQuery.isPending
                    ? 'bg-[#F1F5F9] text-[#475569]'
                    : healthy
                      ? 'bg-[#CCFBF1] text-[#115E59]'
                      : 'bg-[#FEE2E2] text-[#991B1B]',
                )}
              >
                <span
                  aria-hidden="true"
                  className={cn(
                    'size-1.5 rounded-full',
                    healthQuery.isPending ? 'bg-[#94A3B8]' : healthy ? 'bg-[#059669]' : 'bg-[#DC2626]',
                  )}
                />
                {healthQuery.isPending ? '检测中' : healthy ? '运行正常' : '检测异常'}
              </span>
            </div>
          </div>
        </div>

        <Button
          size="sm"
          variant="outline"
          disabled={checking}
          onClick={() => void handleRefresh()}
          className="gap-1.5"
        >
          <RefreshCw aria-hidden="true" className={cn('size-3.5', checking && 'animate-spin')} />
          <span>Check</span>
        </Button>
      </div>

      <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-[#475569]">后端运行版本</span>
            <span
              title={backendSha ?? undefined}
              className="rounded bg-white px-2 py-0.5 font-mono text-xs font-semibold text-[#1D4ED8] ring-1 ring-[#E2E8F0]"
            >
              {healthQuery.isPending ? '…' : shortSha(backendSha)}
            </span>
          </div>
          <p className="mt-1.5 font-mono text-[11px] text-[#64748B]">
            上线时间：{healthQuery.isPending ? '…' : formatDeployedAt(backendDeployedAt)}
          </p>
        </div>

        <div className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-[#475569]">前端运行版本</span>
            <div className="flex items-center gap-1.5">
              {hasFrontendUpdate && (
                <button
                  type="button"
                  onClick={() => window.location.reload()}
                  className="cursor-pointer rounded bg-amber-100 px-1.5 py-0.5 text-[11px] font-medium text-amber-800 transition-colors hover:bg-amber-200"
                >
                  发现新版本 · 刷新
                </button>
              )}
              <span
                title={remoteFrontendSha ?? undefined}
                className="rounded bg-white px-2 py-0.5 font-mono text-xs font-semibold text-[#1D4ED8] ring-1 ring-[#E2E8F0]"
              >
                {frontendVersionQuery.isPending && !localFrontendSha ? '…' : shortSha(remoteFrontendSha)}
              </span>
            </div>
          </div>
          <p className="mt-1.5 font-mono text-[11px] text-[#64748B]">
            构建时间：{frontendVersionQuery.isPending && !localFrontendDeployedAt ? '…' : formatDeployedAt(remoteFrontendDeployedAt)}
            {hasFrontendUpdate && localFrontendSha ? `（当前页 ${shortSha(localFrontendSha)}）` : ''}
          </p>
        </div>
      </div>

      {healthQuery.isError && (
        <p role="alert" className="mt-3 text-xs text-[#DC2626]">
          {healthQuery.error instanceof Error ? healthQuery.error.message : '无法获取 /health 状态'}
        </p>
      )}
    </section>
  );
}

export function ApiManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_APIS_WRITE);
  const apisQuery = useConsoleApis();
  const toggleMutation = useToggleConsoleApi();

  function handleToggle(item: ManagedApiItem, nextEnabled: boolean) {
    if (!canWrite) return;
    toggleMutation.mutate(
      { key: item.key, enabled: nextEnabled },
      {
        onSuccess: (updated) => {
          toast.success(updated.enabled ? `已开放${updated.name}` : `已关闭${updated.name}`);
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '切换接口状态失败');
        },
      },
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <SystemVersionCheckCard />

      {apisQuery.isPending ? (
        <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
          正在加载接口配置…
        </div>
      ) : apisQuery.isError ? (
        <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
          <span>{apisQuery.error instanceof ApiError ? apisQuery.error.message : '加载接口配置失败'}</span>
          <Button size="sm" variant="outline" onClick={() => void apisQuery.refetch()}>重试</Button>
        </div>
      ) : (
        (apisQuery.data ?? []).map((item) => {
          const pending = toggleMutation.isPending && toggleMutation.variables?.key === item.key;
          return (
            <section
              key={item.key}
              className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-[#E2E8F0] bg-white p-5 shadow-[0_1px_2px_rgba(15,23,42,0.03)]"
            >
              <div className="flex min-w-0 flex-1 items-start gap-3.5">
                <span
                  className={cn(
                    'mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-lg',
                    item.enabled ? 'bg-[#DBEAFE] text-[#1D4ED8]' : 'bg-[#F1F5F9] text-[#64748B]',
                  )}
                >
                  <Plug aria-hidden="true" className="size-4" />
                </span>
                <div className="min-w-0 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="font-headline text-[15px] font-semibold text-[#0F172A]">{item.name}</h2>
                    <span className="rounded bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] font-medium text-[#475569]">
                      {item.method} {item.path}
                    </span>
                    <span
                      className={cn(
                        'inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium',
                        item.enabled ? 'bg-[#CCFBF1] text-[#115E59]' : 'bg-[#FEE2E2] text-[#991B1B]',
                      )}
                    >
                      <span
                        aria-hidden="true"
                        className={cn('size-1.5 rounded-full', item.enabled ? 'bg-[#059669]' : 'bg-[#DC2626]')}
                      />
                      {item.enabled ? '已开放' : '已关闭'}
                    </span>
                  </div>
                  <p className="text-[13px] text-[#475569]">{item.description}</p>
                </div>
              </div>

              <div className="flex shrink-0 items-center gap-2">
                <Switch
                  checked={item.enabled}
                  disabled={pending || !canWrite}
                  aria-label={`切换${item.name}`}
                  onCheckedChange={(checked) => handleToggle(item, checked)}
                />
              </div>
            </section>
          );
        })
      )}
    </div>
  );
}
