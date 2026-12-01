// 保留 HTML 按钮属性，集中复用大小、视觉变体、禁用和交互反馈。

import type { ButtonHTMLAttributes } from 'react';
import { cn } from '@/shared/lib/cn';

type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'outline';
type ButtonSize = 'sm' | 'md' | 'icon';

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
}

const variantClasses: Record<ButtonVariant, string> = {
  primary:
    'bg-zinc-900 text-white shadow-2xs hover:bg-zinc-800 active:scale-[0.98] disabled:bg-zinc-300 disabled:text-zinc-50',
  secondary:
    'bg-zinc-100 text-zinc-800 hover:bg-zinc-200/80 active:scale-[0.98] disabled:opacity-50',
  outline:
    'border border-zinc-200 bg-white text-zinc-700 shadow-2xs hover:bg-zinc-50 hover:border-zinc-300 active:scale-[0.98] disabled:opacity-50',
  ghost:
    'text-zinc-600 hover:bg-zinc-100 hover:text-zinc-950 disabled:opacity-50',
  danger:
    'bg-red-600 text-white shadow-2xs hover:bg-red-700 active:scale-[0.98] disabled:bg-red-300',
};

const sizeClasses: Record<ButtonSize, string> = {
  sm: 'h-8 px-3 text-xs rounded-lg',
  md: 'h-9 px-4 text-sm rounded-lg',
  icon: 'h-8 w-8 p-0 rounded-lg',
};

export function Button({
  variant = 'primary',
  size = 'md',
  className,
  // 普通按钮默认不提交所在表单，实际提交入口显式指定 submit。
  type = 'button',
  ...props
}: ButtonProps) {
  return (
    <button
      type={type}
      className={cn(
        'inline-flex items-center justify-center gap-1.5 font-medium transition-all duration-150 cursor-pointer disabled:cursor-not-allowed',
        variantClasses[variant],
        sizeClasses[size],
        className,
      )}
      {...props}
    />
  );
}
