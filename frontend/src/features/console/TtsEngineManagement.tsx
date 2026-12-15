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
      <section className="rounded-2xl border border-outline-variant bg-surface-container-lowest p-5 shadow-subtle dark:bg-surface-container-low">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 items-center gap-3">
            <span
              className={cn(
                'flex size-9 shrink-0 items-center justify-center rounded-xl',
                live?.loaded && !isStopped
                  ? 'bg-primary/14 text-primary'
                  : isStopped
                    ? 'bg-surface-container text-on-surface-variant'
                    : isTransitioning
                      ? 'bg-warning/15 text-warning'
                      : 'bg-error-container text-on-error-container',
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
                <h2 className="font-headline text-[15px] font-semibold text-on-surface">
                  本地 GPU 语音引擎（单卡热切换）
                </h2>
                <span
                  className={cn(
                    'rounded-full px-2.5 py-0.5 text-[11px] font-medium',
                    live?.loaded && !isTransitioning && !isStopped
                      ? 'bg-success/14 text-success'
                      : isStopped
                        ? 'bg-surface-container text-on-surface-variant'
                        : isTransitioning
                          ? 'bg-warning/15 text-warning'
                          : 'bg-error-container text-on-error-container',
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
              <p className="mt-0.5 text-xs text-on-surface-variant">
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
                className="border-error/30 text-error hover:bg-error-container/60"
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
          <div className="mt-4 rounded-xl border border-error/25 bg-error-container px-3.5 py-2.5 text-xs text-on-error-container">
            {getErrorMessage(error, '读取本地语音引擎状态失败')}
          </div>
        ) : (
          <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div className="rounded-xl border border-outline-variant bg-surface-container-low px-3.5 py-2.5 dark:bg-surface-container">
              <div className="text-[11px] text-on-surface-variant">当前运行模型</div>
              <div className="mt-0.5 truncate text-sm font-semibold text-on-surface">
                {live?.model || activeEngine || '—'}
              </div>
            </div>
            <div className="rounded-xl border border-outline-variant bg-surface-container-low px-3.5 py-2.5 dark:bg-surface-container">
              <div className="text-[11px] text-on-surface-variant">输出 / 原生采样率</div>
              <div className="mt-0.5 font-mono text-sm font-semibold tabular-nums text-on-surface">
                {live ? `${live.sample_rate} Hz / ${live.native_sample_rate} Hz` : '—'}
              </div>
            </div>
            <div className="rounded-xl border border-outline-variant bg-surface-container-low px-3.5 py-2.5 dark:bg-surface-container">
              <div className="text-[11px] text-on-surface-variant">已就绪克隆音色</div>
              <div className="mt-0.5 truncate text-sm font-semibold text-on-surface">
                {live?.speakers?.length ? live.speakers.join(', ') : '—'}
              </div>
            </div>
          </div>
        )}
      </section>

      <section className="rounded-2xl border border-outline-variant bg-surface-container-lowest p-5 shadow-subtle dark:bg-surface-container-low">
        <h3 className="font-headline text-sm font-semibold text-on-surface">可插拔引擎列表</h3>
        <p className="mt-1 text-xs text-on-surface-variant">
          配置来源自宿主机外置 config.json，新增引擎无需修改前后端代码。
        </p>

        {isLoading ? (
          <div className="flex items-center justify-center py-10 text-xs text-on-surface-variant">
            <Loader2 className="mr-2 size-4 animate-spin text-primary" />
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
                      ? 'border-primary/50 bg-primary/8'
                      : 'border-outline-variant bg-surface-container-low/50 hover:border-outline dark:bg-surface-container',
                  )}
                >
                  <div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-mono text-sm font-semibold text-on-surface">
                        {eng.id}
                      </span>
                      {isLive && !isStopped && !isTransitioning ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-success/14 px-2 py-0.5 text-[11px] font-medium text-success">
                          <CheckCircle2 className="size-3" />
                          当前在线
                        </span>
                      ) : isConfigured && isStopped ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-surface-container-high px-2 py-0.5 text-[11px] font-medium text-on-surface-variant">
                          <PowerOff className="size-3" />
                          已停止
                        </span>
                      ) : isConfigured ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-warning/15 px-2 py-0.5 text-[11px] font-medium text-warning">
                          <Loader2 className="size-3 animate-spin" />
                          启动中
                        </span>
                      ) : null}
                    </div>
                    <div className="mt-1 text-xs text-on-surface-variant">{eng.label}</div>
                    {!eng.available && (
                      <div className="mt-1.5 text-[11px] text-warning">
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
