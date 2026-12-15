import { AudioLines, CheckCircle2, Loader2, RefreshCw } from 'lucide-react';
import { toast } from 'sonner';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { useConsoleTtsEngines, useSwitchTtsEngine } from './api';

export function TtsEngineManagement() {
  const { data, isLoading, isFetching, isError, error, refetch } = useConsoleTtsEngines();
  const switchMutation = useSwitchTtsEngine();

  const live = data?.live;
  const activeEngine = data?.active_engine ?? '';
  const isTransitioning = Boolean(
    data && (!live?.loaded || (live?.engine && live.engine !== activeEngine)),
  );

  async function handleSwitch(engineId: string) {
    if (engineId === activeEngine && live?.loaded) return;
    try {
      const res = await switchMutation.mutateAsync({ engine: engineId });
      toast.success(res.message || `已触发切换至 ${engineId}`);
      void refetch();
    } catch (err) {
      toast.error(getErrorMessage(err, '切换语音引擎失败'));
    }
  }

  return (
    <div className="space-y-5">
      <section className="rounded-xl border border-[#E2E8F0] bg-white p-5 shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 items-center gap-3">
            <span
              className={cn(
                'flex size-9 shrink-0 items-center justify-center rounded-lg',
                live?.loaded
                  ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                  : isTransitioning
                    ? 'bg-[#FEF3C7] text-[#B45309]'
                    : 'bg-[#FEE2E2] text-[#DC2626]',
              )}
            >
              {isTransitioning ? (
                <Loader2 aria-hidden="true" className="size-4 animate-spin" />
              ) : (
                <AudioLines aria-hidden="true" className="size-4" />
              )}
            </span>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="font-headline text-[15px] font-semibold text-[#0F172A]">
                  本地 GPU 语音引擎（单卡热切换）
                </h2>
                <span
                  className={cn(
                    'rounded-full px-2 py-0.5 text-[11px] font-medium',
                    live?.loaded && !isTransitioning
                      ? 'bg-[#DCFCE7] text-[#15803D]'
                      : isTransitioning
                        ? 'bg-[#FEF3C7] text-[#B45309]'
                        : 'bg-[#FEE2E2] text-[#DC2626]',
                  )}
                >
                  {live?.loaded && !isTransitioning
                    ? '运行中'
                    : isTransitioning
                      ? '加载/切换中...'
                      : '未就绪'}
                </span>
              </div>
              <p className="mt-0.5 text-xs text-[#64748B]">
                本地 GPU 运行，切换引擎将平滑重启本地 TTS 服务（约 20–45 秒），完成后音色名称自动同步。
              </p>
            </div>
          </div>

          <Button
            size="sm"
            variant="outline"
            disabled={isFetching}
            onClick={() => void refetch()}
          >
            <RefreshCw className={cn('mr-1.5 size-3.5', isFetching && 'animate-spin')} />
            刷新状态
          </Button>
        </div>

        {isError ? (
          <div className="mt-4 rounded-lg border border-red-200 bg-red-50 px-3.5 py-2.5 text-xs text-red-700">
            {getErrorMessage(error, '读取本地语音引擎状态失败')}
          </div>
        ) : (
          <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5">
              <div className="text-[11px] text-[#64748B]">当前运行模型</div>
              <div className="mt-0.5 truncate text-sm font-semibold text-[#0F172A]">
                {live?.model || activeEngine || '—'}
              </div>
            </div>
            <div className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5">
              <div className="text-[11px] text-[#64748B]">输出 / 原生采样率</div>
              <div className="mt-0.5 text-sm font-semibold text-[#0F172A]">
                {live ? `${live.sample_rate} Hz / ${live.native_sample_rate} Hz` : '—'}
              </div>
            </div>
            <div className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5">
              <div className="text-[11px] text-[#64748B]">已就绪克隆音色</div>
              <div className="mt-0.5 truncate text-sm font-semibold text-[#0F172A]">
                {live?.speakers?.length ? live.speakers.join(', ') : '—'}
              </div>
            </div>
          </div>
        )}
      </section>

      <section className="rounded-xl border border-[#E2E8F0] bg-white p-5 shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
        <h3 className="text-sm font-semibold text-[#0F172A]">可插拔引擎列表</h3>
        <p className="mt-1 text-xs text-[#64748B]">
          配置来源自宿主机外置 config.json，新增引擎无需修改前后端代码。
        </p>

        {isLoading ? (
          <div className="flex items-center justify-center py-10 text-xs text-[#64748B]">
            <Loader2 className="mr-2 size-4 animate-spin" />
            正在读取引擎配置...
          </div>
        ) : (
          <div className="mt-4 grid grid-cols-1 gap-3 md:grid-cols-3">
            {(data?.engines ?? []).map((eng) => {
              const isConfigured = eng.id === activeEngine;
              const isLive = eng.id === live?.engine && Boolean(live?.loaded);
              return (
                <div
                  key={eng.id}
                  className={cn(
                    'flex flex-col justify-between rounded-xl border p-4 transition-colors',
                    isConfigured
                      ? 'border-[#2563EB] bg-[#EFF6FF]/60'
                      : 'border-[#E2E8F0] bg-white hover:border-[#CBD5E1]',
                  )}
                >
                  <div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-mono text-sm font-semibold text-[#0F172A]">
                        {eng.id}
                      </span>
                      {isLive ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-[#DCFCE7] px-2 py-0.5 text-[11px] font-medium text-[#15803D]">
                          <CheckCircle2 className="size-3" />
                          当前在线
                        </span>
                      ) : isConfigured ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-[#FEF3C7] px-2 py-0.5 text-[11px] font-medium text-[#B45309]">
                          <Loader2 className="size-3 animate-spin" />
                          启动中
                        </span>
                      ) : null}
                    </div>
                    <div className="mt-1 text-xs text-[#475569]">{eng.label}</div>
                    {!eng.available && (
                      <div className="mt-1.5 text-[11px] text-amber-700">
                        运行环境未安装
                      </div>
                    )}
                  </div>

                  <div className="mt-4">
                    <Button
                      size="sm"
                      variant={isConfigured ? 'outline' : 'primary'}
                      className="w-full"
                      disabled={
                        !eng.available ||
                        switchMutation.isPending ||
                        (isConfigured && Boolean(live?.loaded))
                      }
                      onClick={() => void handleSwitch(eng.id)}
                    >
                      {isLive
                        ? '正在运行'
                        : isConfigured
                          ? '正在加载...'
                          : '切换至此引擎'}
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
}
