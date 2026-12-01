// 短状态标签的基础样式。语义由业务模块转换成对应色调。

import type { HTMLAttributes } from 'react';
import { cn } from '@/shared/lib/cn';

type BadgeTone = 'neutral' | 'blue' | 'green' | 'amber' | 'red';

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: BadgeTone;
}

const toneClasses: Record<BadgeTone, string> = {
  neutral: 'bg-zinc-100 text-zinc-600 border-zinc-200/80',
  blue: 'bg-indigo-50 text-indigo-700 border-indigo-200/80',
  green: 'bg-emerald-50 text-emerald-700 border-emerald-200/80',
  amber: 'bg-amber-50 text-amber-700 border-amber-200/80',
  red: 'bg-red-50 text-red-700 border-red-200/80',
};

export function Badge({ tone = 'neutral', className, ...props }: BadgeProps) {
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium tracking-tight',
        toneClasses[tone],
        className,
      )}
      {...props}
    />
  );
}
