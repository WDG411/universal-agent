// 工作台顶部系统公告组件：单条紧凑轮播（避免多条堆叠占屏）、级别徽章、点击展开完整公告详情弹窗与已读忽略。

import { useEffect, useState } from 'react';
import {
  AlertTriangle,
  ChevronLeft,
  ChevronRight,
  Info,
  Megaphone,
  X,
} from 'lucide-react';
import type { AnnouncementItem, AnnouncementLevel } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { cn } from '@/shared/lib/cn';
import { formatDateTime } from '@/shared/lib/format';
import { useActiveAnnouncements } from './api';

const DISMISSED_KEY = 'universal_agent_dismissed_announcements';

function loadDismissed(): string[] {
  try {
    const raw = localStorage.getItem(DISMISSED_KEY);
    const parsed = raw ? (JSON.parse(raw) as unknown) : [];
    return Array.isArray(parsed) ? parsed.filter((v): v is string => typeof v === 'string') : [];
  } catch {
    return [];
  }
}

const LEVEL_META: Record<
  AnnouncementLevel,
  {
    label: string;
    barClass: string;
    badgeClass: string;
    Icon: typeof Info;
  }
> = {
  info: {
    label: '系统通知',
    barClass: 'border-[#BFDBFE]/80 bg-[#EFF6FF]/90 text-[#1E3A8A]',
    badgeClass: 'bg-[#DBEAFE] text-[#1D4ED8]',
    Icon: Info,
  },
  warning: {
    label: '维护提醒',
    barClass: 'border-[#FDE68A]/90 bg-[#FFFBEB]/95 text-[#92400E]',
    badgeClass: 'bg-[#FEF3C7] text-[#B45309]',
    Icon: AlertTriangle,
  },
  important: {
    label: '重要公告',
    barClass: 'border-[#FECACA]/90 bg-[#FEF2F2]/95 text-[#991B1B]',
    badgeClass: 'bg-[#FEE2E2] text-[#DC2626]',
    Icon: Megaphone,
  },
};

export function AnnouncementBanner() {
  const { data } = useActiveAnnouncements();
  const [dismissed, setDismissed] = useState<string[]>(loadDismissed);
  const [activeIndex, setActiveIndex] = useState(0);
  const [paused, setPaused] = useState(false);
  const [detailItem, setDetailItem] = useState<AnnouncementItem | null>(null);

  const visible = (data ?? []).filter(
    (item) => !dismissed.includes(`${item.id}:${item.updated_at}`),
  );

  // 多条公告时每 8 秒自动轮播，悬停或打开详情弹窗时暂停
  useEffect(() => {
    if (visible.length <= 1 || paused || detailItem !== null) return;
    const timer = window.setInterval(() => {
      setActiveIndex((prev) => (prev + 1) % visible.length);
    }, 8000);
    return () => window.clearInterval(timer);
  }, [visible.length, paused, detailItem]);

  if (visible.length === 0) return null;

  const safeIndex = activeIndex % visible.length;
  const current = visible[safeIndex];
  const meta = LEVEL_META[current.level];
  const Icon = meta.Icon;

  function dismissItem(item: AnnouncementItem) {
    const key = `${item.id}:${item.updated_at}`;
    setDismissed((prev) => {
      const next = [...prev.slice(-49), key];
      try {
        localStorage.setItem(DISMISSED_KEY, JSON.stringify(next));
      } catch {
        // 忽略本地存储空间受限
      }
      return next;
    });
    if (detailItem?.id === item.id) {
      setDetailItem(null);
    }
  }

  return (
    <>
      <div
        className="shrink-0 border-b border-[#E2E8F0] bg-[#F8FAFC] px-3 py-1.5 sm:px-4"
        onMouseEnter={() => setPaused(true)}
        onMouseLeave={() => setPaused(false)}
      >
        <div
          role="status"
          className={cn(
            'flex items-center justify-between gap-2 rounded-xl border px-3 py-1.5 text-xs transition-colors',
            meta.barClass,
          )}
        >
          {/* 左侧主内容区：点击打开公告完整详情弹窗 */}
          <button
            type="button"
            onClick={() => setDetailItem(current)}
            className="group flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left focus:outline-none"
          >
            <span
              className={cn(
                'inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] font-semibold',
                meta.badgeClass,
              )}
            >
              <Icon aria-hidden="true" className="size-3" />
              {meta.label}
            </span>
            <span className="shrink-0 font-semibold">{current.title}</span>
            <span className="min-w-0 flex-1 truncate opacity-85 group-hover:underline">
              {current.content}
            </span>
            <span className="hidden shrink-0 text-[11px] font-medium opacity-75 group-hover:opacity-100 sm:inline">
              查看详情
            </span>
          </button>

          {/* 右侧操作：多条轮播切换 + 忽略关闭 */}
          <div className="flex shrink-0 items-center gap-1">
            {visible.length > 1 && (
              <div className="mr-1 inline-flex items-center gap-0.5 rounded-md bg-black/5 px-1 py-0.5 text-[11px]">
                <button
                  type="button"
                  aria-label="上一条公告"
                  onClick={() => setActiveIndex((safeIndex - 1 + visible.length) % visible.length)}
                  className="inline-flex size-4 cursor-pointer items-center justify-center rounded hover:bg-black/10"
                >
                  <ChevronLeft className="size-3" />
                </button>
                <span className="px-1 font-mono text-[10px]">
                  {safeIndex + 1}/{visible.length}
                </span>
                <button
                  type="button"
                  aria-label="下一条公告"
                  onClick={() => setActiveIndex((safeIndex + 1) % visible.length)}
                  className="inline-flex size-4 cursor-pointer items-center justify-center rounded hover:bg-black/10"
                >
                  <ChevronRight className="size-3" />
                </button>
              </div>
            )}

            <button
              type="button"
              aria-label={`忽略公告 ${current.title}`}
              title="不再提示此公告"
              onClick={() => dismissItem(current)}
              className="inline-flex size-5 shrink-0 cursor-pointer items-center justify-center rounded hover:bg-black/10"
            >
              <X aria-hidden="true" className="size-3.5" />
            </button>
          </div>
        </div>
      </div>

      {/* 公告完整详情弹窗 */}
      <DialogRoot open={detailItem !== null} onOpenChange={(open) => !open && setDetailItem(null)}>
        {detailItem && (
          <DialogContent
            title={detailItem.title}
            description={`发布 / 更新于 ${formatDateTime(detailItem.updated_at)}`}
            className="max-w-lg"
          >
            <div className="space-y-4">
              <div className="flex items-center gap-2">
                <span
                  className={cn(
                    'inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium',
                    LEVEL_META[detailItem.level].badgeClass,
                  )}
                >
                  {LEVEL_META[detailItem.level].label}
                </span>
              </div>

              <div className="max-h-80 overflow-y-auto rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-4 text-sm leading-relaxed whitespace-pre-wrap text-[#1E293B]">
                {detailItem.content}
              </div>

              <div className="flex items-center justify-end gap-2 pt-1">
                <Button variant="ghost" size="sm" onClick={() => setDetailItem(null)}>
                  稍后再看
                </Button>
                <Button size="sm" onClick={() => dismissItem(detailItem)}>
                  已知晓，不再提示
                </Button>
              </div>
            </div>
          </DialogContent>
        )}
      </DialogRoot>
    </>
  );
}
