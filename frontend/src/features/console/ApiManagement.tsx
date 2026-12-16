import { useQuery } from '@tanstack/react-query';
import { Activity, Plug, RefreshCw } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ManagedApiItem } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import {
  fetchLatestFrontendVersion,
  getLoadedFrontendVersion,
  isTrackableSha,
  notifyFrontendUpdateAvailable,
} from '@/shared/lib/versionCheck';
import { useConsoleApis, useToggleConsoleApi } from './api';

interface HealthCheckPayload {
  status: string;
  git_sha?: string | null;
  deployed_at?: string | null;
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

function SystemVersionCheckCard() {
  const loadedFrontend = getLoadedFrontendVersion();
  const localFrontendSha = loadedFrontend.git_sha;
  const localFrontendDeployedAt = loadedFrontend.deployed_at;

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
    isTrackableSha(localFrontendSha) && isTrackableSha(remoteFrontendSha) && localFrontendSha !== remoteFrontendSha,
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
    if (isTrackableSha(localFrontendSha) && isTrackableSha(nextFrontendSha) && localFrontendSha !== nextFrontendSha) {
      notifyFrontendUpdateAvailable(nextFrontendSha);
      return;
    }
    const parts: string[] = [];
    if (nextBackendSha) parts.push(`后端 ${shortSha(nextBackendSha)}`);
    if (nextFrontendSha) parts.push(`前端 ${shortSha(nextFrontendSha)}`);
    toast.success(parts.length ? `已是最新版本 · ${parts.join(' / ')}` : '检查通过');
  }

  return (
    <section className="rounded-2xl border border-outline-variant bg-surface-container-lowest p-5 shadow-subtle dark:bg-surface-container-low">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <span
            className={cn(
              'flex size-9 shrink-0 items-center justify-center rounded-xl',
              healthy ? 'bg-primary/14 text-primary' : 'bg-error-container text-on-error-container',
            )}
          >
            <Activity aria-hidden="true" className="size-4" />
          </span>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-headline text-[15px] font-semibold text-on-surface">系统版本与健康检查</h2>
              <span className="rounded-md bg-surface-container px-2 py-0.5 font-mono text-[11px] font-medium text-on-surface-variant">
                GET /health
              </span>
              <span
                className={cn(
                  'inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-medium',
                  healthQuery.isPending
                    ? 'bg-surface-container text-on-surface-variant'
                    : healthy
                      ? 'bg-success/14 text-success'
                      : 'bg-error-container text-on-error-container',
                )}
              >
                <span
                  aria-hidden="true"
                  className={cn(
                    'size-1.5 rounded-full',
                    healthQuery.isPending ? 'bg-outline' : healthy ? 'bg-success' : 'bg-error',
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
          <span>检查</span>
        </Button>
      </div>

      <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="rounded-xl border border-outline-variant bg-surface-container-low px-3.5 py-2.5 dark:bg-surface-container">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-on-surface-variant">后端运行版本</span>
            <span
              title={backendSha ?? undefined}
              className="rounded-md bg-surface-container-lowest px-2 py-0.5 font-mono text-xs font-semibold text-primary ring-1 ring-outline-variant dark:bg-surface-container-high"
            >
              {healthQuery.isPending ? '…' : shortSha(backendSha)}
            </span>
          </div>
          <p className="mt-1.5 font-mono text-[11px] tabular-nums text-on-surface-variant">
            上线时间：{healthQuery.isPending ? '…' : formatDeployedAt(backendDeployedAt)}
          </p>
        </div>

        <div className="rounded-xl border border-outline-variant bg-surface-container-low px-3.5 py-2.5 dark:bg-surface-container">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-on-surface-variant">前端运行版本</span>
            <div className="flex items-center gap-1.5">
              {hasFrontendUpdate && (
                <button
                  type="button"
                  onClick={() => window.location.reload()}
                  className="cursor-pointer rounded-md bg-warning/18 px-1.5 py-0.5 text-[11px] font-medium text-warning transition-colors hover:bg-warning/28"
                >
                  刷新
                </button>
              )}
              <span
                title={remoteFrontendSha ?? undefined}
                className="rounded-md bg-surface-container-lowest px-2 py-0.5 font-mono text-xs font-semibold text-primary ring-1 ring-outline-variant dark:bg-surface-container-high"
              >
                {frontendVersionQuery.isPending && !localFrontendSha ? '…' : shortSha(remoteFrontendSha)}
              </span>
            </div>
          </div>
          <p className="mt-1.5 font-mono text-[11px] tabular-nums text-on-surface-variant">
            构建时间：{frontendVersionQuery.isPending && !localFrontendDeployedAt ? '…' : formatDeployedAt(remoteFrontendDeployedAt)}
          </p>
        </div>
      </div>

      {healthQuery.isError && (
        <p role="alert" className="mt-3 text-xs text-error">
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
          if (updated.key === 'knowledge_entry') {
            toast.success(
              updated.enabled
                ? '已开放知识库功能入口，并已启动 Milvus 服务'
                : '已关闭知识库功能入口，并已停止 Milvus 服务',
            );
          } else {
            toast.success(updated.enabled ? `已开放${updated.name}` : `已关闭${updated.name}`);
          }
        },
        onError: (err) => {
          toast.error(getErrorMessage(err, '切换接口状态失败'));
        },
      },
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <SystemVersionCheckCard />

      {apisQuery.isPending ? (
        <div role="status" className="rounded-2xl border border-outline-variant bg-surface-container-lowest px-5 py-10 text-center text-sm text-on-surface-variant dark:bg-surface-container-low">
          正在加载接口配置…
        </div>
      ) : apisQuery.isError ? (
        <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-error/25 bg-error-container px-4 py-3 text-sm text-on-error-container">
          <span>{getErrorMessage(apisQuery.error, '加载接口配置失败')}</span>
          <Button size="sm" variant="outline" onClick={() => void apisQuery.refetch()}>重试</Button>
        </div>
      ) : (
        (apisQuery.data ?? []).map((item) => {
          const pending = toggleMutation.isPending && toggleMutation.variables?.key === item.key;
          return (
            <section
              key={item.key}
              className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-outline-variant bg-surface-container-lowest p-5 shadow-subtle dark:bg-surface-container-low"
            >
              <div className="flex min-w-0 flex-1 items-start gap-3.5">
                <span
                  className={cn(
                    'mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-xl',
                    item.enabled ? 'bg-primary/14 text-primary' : 'bg-surface-container text-on-surface-variant',
                  )}
                >
                  <Plug aria-hidden="true" className="size-4" />
                </span>
                <div className="min-w-0 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="font-headline text-[15px] font-semibold text-on-surface">{item.name}</h2>
                    <span className="rounded-md bg-surface-container px-2 py-0.5 font-mono text-[11px] font-medium text-on-surface-variant">
                      {item.method} {item.path}
                    </span>
                    <span
                      className={cn(
                        'inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-medium',
                        item.enabled ? 'bg-success/14 text-success' : 'bg-error-container text-on-error-container',
                      )}
                    >
                      <span
                        aria-hidden="true"
                        className={cn('size-1.5 rounded-full', item.enabled ? 'bg-success' : 'bg-error')}
                      />
                      {item.enabled ? '已开放' : '已关闭'}
                    </span>
                  </div>
                  <p className="text-[13px] text-on-surface-variant">{item.description}</p>
                </div>
              </div>

              <div className="flex shrink-0 items-center gap-2.5">
                {pending && item.key === 'knowledge_entry' && (
                  <span className="text-xs text-on-surface-variant">
                    {toggleMutation.variables?.enabled ? '正在启动 Milvus…' : '正在停止 Milvus…'}
                  </span>
                )}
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
