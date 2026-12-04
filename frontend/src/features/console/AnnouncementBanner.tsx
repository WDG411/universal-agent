import { useState } from 'react';
import { Megaphone, X } from 'lucide-react';
import type { AnnouncementLevel } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';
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

const BANNER_STYLE: Record<AnnouncementLevel, string> = {
  info: 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1E3A8A]',
  warning: 'border-[#FDE68A] bg-[#FFFBEB] text-[#92400E]',
  important: 'border-[#FECACA] bg-[#FEF2F2] text-[#991B1B]',
};

export function AnnouncementBanner() {
  const { data } = useActiveAnnouncements();
  const [dismissed, setDismissed] = useState<string[]>(loadDismissed);

  const visible = (data ?? []).filter((item) => !dismissed.includes(`${item.id}:${item.updated_at}`));
  if (visible.length === 0) return null;

  function dismiss(key: string) {
    setDismissed((prev) => {
      const next = [...prev.slice(-49), key];
      try {
        localStorage.setItem(DISMISSED_KEY, JSON.stringify(next));
      } catch {
        // 忽略本地存储空间受限
      }
      return next;
    });
  }

  return (
    <div className="flex shrink-0 flex-col gap-1.5 border-b border-[#E2E8F0] bg-[#F8FAFC] px-3 py-2 sm:px-4">
      {visible.map((item) => {
        const key = `${item.id}:${item.updated_at}`;
        return (
          <div
            key={item.id}
            role="status"
            className={cn(
              'flex items-start justify-between gap-2.5 rounded-lg border px-3 py-1.5 text-xs sm:items-center sm:gap-3',
              BANNER_STYLE[item.level],
            )}
          >
            <div className="flex min-w-0 flex-1 items-start gap-2 sm:items-center">
              <Megaphone aria-hidden="true" className="mt-0.5 size-3.5 shrink-0 sm:mt-0" />
              <div className="flex min-w-0 flex-1 flex-col gap-0.5 sm:flex-row sm:items-center sm:gap-2">
                <span className="shrink-0 font-semibold">{item.title}</span>
                <span className="line-clamp-2 opacity-90 sm:truncate">{item.content}</span>
              </div>
            </div>
            <button
              type="button"
              aria-label={`关闭公告 ${item.title}`}
              onClick={() => dismiss(key)}
              className="inline-flex size-5 shrink-0 cursor-pointer items-center justify-center rounded hover:bg-black/5"
            >
              <X aria-hidden="true" className="size-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
