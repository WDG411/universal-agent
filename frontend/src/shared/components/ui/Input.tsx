// 保留原生字段校验和输入属性，使用暖纸面/炭黑语义令牌集中管理视觉样式。

import type { InputHTMLAttributes } from 'react';
import { cn } from '@/shared/lib/cn';

export function Input({ className, ...props }: InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      className={cn(
        'h-9 w-full rounded-xl border border-outline-variant bg-surface-container-lowest px-3 text-sm text-on-surface placeholder:text-on-surface-variant/65 shadow-subtle transition-all hover:border-outline focus:border-primary focus:outline-none focus:ring-3 focus:ring-primary/15 disabled:bg-surface-container disabled:text-on-surface-variant/50',
        className,
      )}
      {...props}
    />
  );
}
