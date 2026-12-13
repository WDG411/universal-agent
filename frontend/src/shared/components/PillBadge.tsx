import type { ReactNode } from 'react';
import { cn } from '@/shared/lib/cn';

export type PillBadgeTone = 'neutral' | 'success' | 'warning' | 'danger' | 'info';

interface PillBadgeProps {
  children: ReactNode;
  tone?: PillBadgeTone;
  className?: string;
}

const TONE_CLASS_MAP: Record<PillBadgeTone, string> = {
  neutral: 'bg-slate-100 text-slate-600',
  success: 'bg-emerald-50 text-emerald-700',
  warning: 'bg-amber-50 text-amber-700',
  danger: 'bg-rose-50 text-rose-700',
  info: 'bg-sky-50 text-sky-700',
};

export function PillBadge({ children, tone = 'neutral', className }: PillBadgeProps) {
  return (
    <span
      className={cn(
        'inline-flex items-center rounded px-1.5 py-0.5 text-[11px] font-medium leading-none',
        TONE_CLASS_MAP[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}
