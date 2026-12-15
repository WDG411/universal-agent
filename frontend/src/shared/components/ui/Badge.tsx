// 短状态标签：全站遵循暖陶土/暖青铜语义体系（严禁绿色系），兼容既有 tone 契约。

import type { HTMLAttributes } from 'react';
import { cn } from '@/shared/lib/cn';

type BadgeTone = 'neutral' | 'blue' | 'green' | 'amber' | 'red';

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: BadgeTone;
}

const toneClasses: Record<BadgeTone, string> = {
  neutral: 'bg-surface-container text-on-surface-variant border-outline-variant',
  blue: 'bg-primary/12 text-primary border-primary/25',
  // 成功态遵循设计规范：使用暖青铜色 --color-success，禁止翠绿
  green: 'bg-success/12 text-success border-success/25',
  amber: 'bg-warning/12 text-warning border-warning/25',
  red: 'bg-error-container text-on-error-container border-error/25',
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
