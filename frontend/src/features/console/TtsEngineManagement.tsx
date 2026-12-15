import { useEffect, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { AudioLines, CheckCircle2, Loader2, Power, PowerOff, RefreshCw } from 'lucide-react';
import { toast } from 'sonner';
import { voiceConfigKey } from '@/protocol/voice';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { useConsoleTtsEngines, usePowerTtsEngine, useSwitchTtsEngine } from './api';

export function TtsEngineManagement() {
  const queryClient = useQueryClient();
  const { data, isLoading, isFetching, isError, error, refetch } = useConsoleTtsEngines();
  const switchMutation = useSwitchTtsEngine();
  const powerMutation = usePowerTtsEngine();

  const live = data?.live;
  const activeEngine = data?.active_engine ?? '';
  const isStopped = Boolean(data && (data.service_active === false || live?.status === 'stopped'));
  const isTransitioning = Boolean(
    data && !isStopped && (!live?.loaded || (live?.engine && live.engine !== activeEngine)),
  );
  const isBusy = switchMutation.isPending || powerMutation.isPending;

  // Whenever the engine finishes loading/switching or stops, refresh cached /voice/config
  // so voice pickers immediately display the newly active model's speakers.
  const settledSigRef = useRef<string | null>(null);
  useEffect(() => {
    if (!data || isTransitioning) return;
    const sig = `${isStopped}:${Boolean(live?.loaded)}:${live?.engine ?? ''}:${activeEngine}`;
    if (settledSigRef.current !== null && settledSigRef.current !== sig) {
      void queryClient.invalidateQueries({ queryKey: voiceConfigKey });
    }
    settledSigRef.current = sig;
  }, [activeEngine, data, isStopped, isTransitioning, live?.engine, live?.loaded, queryClient]);

  async function handleSwitch(engineId: string) {
    if (engineId === activeEngine && live?.loaded && !isStopped) return;
    try {
      const res = await switchMutation.mutateAsync({ engine: engineId });
      toast.success(res.message || `已触发切换至 ${engineId}`);
      void refetch();
    } catch (err) {
      toast.error(getErrorMessage(err, '切换语音引擎失败'));
    }
  }

  async function handlePower(action: 'start' | 'stop') {
    try {
      const res = await powerMutation.mutateAsync({ action });
      toast.success(res.message || (action === 'stop' ? '已停止语音引擎' : '已触发启动语音引擎'));
      void refetch();
    } catch (err) {
      toast.error(getErrorMessage(err, action === 'stop' ? '停止语音引擎失败' : '启动语音引擎失败'));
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
                live?.loaded && !isStopped
                  ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                  : isStopped
                    ? 'bg-[#F1F5F9] text-[#64748B]'
                    : isTransitioning
                      ? 'bg-[#FEF3C7] text-[#B45309]'
                      : 'bg-[#FEE2E2] text-[#DC2626]',
              )}
            >
              {isTransitioning ? (
                <Loader2 aria-hidden="true" className="size-4 animate-spin" />
              ) : isStopped ? (
                <PowerOff aria-hidden="true" className="size-4" />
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
                    live?.loaded && !isTransitioning && !isStopped
                      ? 'bg-[#DCFCE7] text-[#15803D]'
                      : isStopped
                        ? 'bg-[#F1F5F9] text-[#475569]'
                        : isTransitioning
                          ? 'bg-[#FEF3C7] text-[#B45309]'
                          : 'bg-[#FEE2E2] text-[#DC2626]',
                  )}
                >
                  {live?.loaded && !isTransitioning && !isStopped
                    ? '运行中'
                    : isStopped
                      ? '已停止（显存已释放）'
                      : isTransitioning
                        ? '加载/切换中...'
                        : '未就绪'}
                </span>
              </div>
              <p className="mt-0.5 text-xs text-[#64748B]">
                本地 GPU 运行，平时不用实时语音可随时停止服务释放显卡显存；启动或切换约需 20–45 秒。
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {isStopped ? (
              <Button
                size="sm"
                variant="primary"
                disabled={isBusy}
                onClick={() => void handlePower('start')}
              >
                <Power className="mr-1.5 size-3.5" />
                {powerMutation.isPending ? '启动中...' : '启动服务'}
              </Button>
            ) : (
              <Button
                size="sm"
                variant="outline"
                className="border-red-200 text-red-600 hover:bg-red-50 hover:text-red-700"
                disabled={isBusy || !data}
                onClick={() => void handlePower('stop')}
              >
                <PowerOff className="mr-1.5 size-3.5" />
                {powerMutation.isPending ? '停止中...' : '停止释放显存'}
              </Button>
            )}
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
                      {isLive && !isStopped && !isTransitioning ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-[#DCFCE7] px-2 py-0.5 text-[11px] font-medium text-[#15803D]">
                          <CheckCircle2 className="size-3" />
                          当前在线
                        </span>
                      ) : isConfigured && isStopped ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-medium text-[#475569]">
                          <PowerOff className="size-3" />
                          已停止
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
                      variant={isConfigured && !isStopped ? 'outline' : 'primary'}
                      className="w-full"
                      disabled={
                        !eng.available ||
                        isBusy ||
                        isTransitioning ||
                        (isConfigured && !isStopped)
                      }
                      onClick={() =>
                        void (isConfigured && isStopped ? handlePower('start') : handleSwitch(eng.id))
                      }
                    >
                      {isLive && !isStopped && !isTransitioning
                        ? '正在运行'
                        : isConfigured && isStopped
                          ? '启动此引擎'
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
