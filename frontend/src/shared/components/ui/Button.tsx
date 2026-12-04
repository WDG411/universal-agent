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
    'bg-[#1D4ED8] text-white shadow-[0_1px_2px_rgba(29,78,216,0.18)] hover:bg-[#2563EB] active:scale-[0.985] disabled:bg-slate-200 disabled:text-slate-400 disabled:shadow-none',
  brand:
    'bg-[#1D4ED8] text-white shadow-[0_2px_8px_rgba(29,78,216,0.22)] hover:bg-[#2563EB] active:scale-[0.985] disabled:bg-slate-200 disabled:text-slate-400 disabled:shadow-none',
  secondary:
    'bg-[#F1F5F9] text-[#0F172A] hover:bg-[#E2E8F0] active:scale-[0.985] disabled:opacity-50',
  outline:
    'border border-[#E2E8F0] bg-white text-[#0F172A] hover:bg-[#F1F5F9] hover:border-slate-300 active:scale-[0.985] disabled:opacity-50',
  ghost:
    'text-[#475569] hover:bg-[#F1F5F9] hover:text-[#0F172A] disabled:opacity-50',
  danger:
    'bg-[#DC2626] text-white shadow-[0_1px_2px_rgba(220,38,38,0.18)] hover:bg-red-700 active:scale-[0.985] disabled:bg-red-300',
};

const sizeClasses: Record<ButtonSize, string> = {
  sm: 'h-8 px-3.5 text-xs rounded-full',
  md: 'h-9 px-4 text-[13px] rounded-full',
  lg: 'h-11 px-5 text-sm rounded-full',
  icon: 'h-8 w-8 p-0 rounded-full',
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
        'inline-flex items-center justify-center gap-1.5 font-medium transition-colors duration-150 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 focus-visible:ring-offset-1 disabled:cursor-not-allowed',
        variantClasses[variant],
        sizeClasses[size],
        className,
      )}
      {...props}
    />
  );
}
