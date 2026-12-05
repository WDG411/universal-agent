import { Plug } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { ManagedApiItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import { useConsoleApis, useToggleConsoleApi } from './api';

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

  if (apisQuery.isPending) {
    return (
      <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
        正在加载接口配置…
      </div>
    );
  }

  if (apisQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{apisQuery.error instanceof ApiError ? apisQuery.error.message : '加载接口配置失败'}</span>
        <Button size="sm" variant="outline" onClick={() => void apisQuery.refetch()}>重试</Button>
      </div>
    );
  }

  const items = apisQuery.data ?? [];

  return (
    <div className="flex flex-col gap-3">
      {items.map((item) => {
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
      })}
    </div>
  );
}
