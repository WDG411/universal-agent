// 保留 HTML 按钮属性，集中复用大小、视觉变体、禁用和交互反馈。

import type { ButtonHTMLAttributes } from 'react';
import { cn } from '@/shared/lib/cn';

type ButtonVariant = 'primary' | 'brand' | 'secondary' | 'ghost' | 'danger' | 'outline';
type ButtonSize = 'sm' | 'md' | 'lg' | 'icon';

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
}

const variantClasses: Record<ButtonVariant, string> = {
  primary:
    'bg-slate-900 text-white shadow-[0_1px_2px_rgba(15,23,42,0.12)] hover:bg-slate-800 active:scale-[0.985] disabled:bg-slate-300 disabled:text-slate-50',
  brand:
    'bg-gradient-to-r from-blue-600 to-indigo-600 text-white shadow-[0_6px_18px_rgba(37,99,235,0.26)] hover:from-blue-700 hover:to-indigo-700 hover:shadow-[0_8px_22px_rgba(37,99,235,0.34)] active:scale-[0.985] disabled:from-slate-300 disabled:to-slate-300 disabled:shadow-none',
  secondary:
    'bg-slate-100 text-slate-800 hover:bg-slate-200/80 active:scale-[0.985] disabled:opacity-50',
  outline:
    'border border-slate-200/90 bg-white text-slate-700 shadow-[0_1px_2px_rgba(15,23,42,0.03)] hover:bg-slate-50 hover:border-slate-300 hover:text-slate-950 active:scale-[0.985] disabled:opacity-50',
  ghost:
    'text-slate-600 hover:bg-slate-100 hover:text-slate-950 disabled:opacity-50',
  danger:
    'bg-red-600 text-white shadow-[0_1px_2px_rgba(220,38,38,0.18)] hover:bg-red-700 active:scale-[0.985] disabled:bg-red-300',
};

const sizeClasses: Record<ButtonSize, string> = {
  sm: 'h-8 px-3 text-xs rounded-lg',
  md: 'h-9 px-4 text-sm rounded-xl',
  lg: 'h-11 px-5 text-sm rounded-xl',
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
        'inline-flex items-center justify-center gap-1.5 font-medium transition-all duration-150 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/35 focus-visible:ring-offset-1 disabled:cursor-not-allowed',
        variantClasses[variant],
        sizeClasses[size],
        className,
      )}
      {...props}
    />
  );
}
