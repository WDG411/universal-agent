// 保留 HTML 按钮属性，集中复用大小、暖陶土/暖纸面语义变体、禁用与交互反馈。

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
    'bg-primary text-on-primary shadow-subtle hover:bg-primary-container hover:text-on-primary-container active:scale-[0.985] disabled:bg-surface-container-high disabled:text-on-surface-variant/50 disabled:shadow-none',
  brand:
    'bg-primary text-on-primary shadow-subtle hover:bg-primary-container hover:text-on-primary-container active:scale-[0.985] disabled:bg-surface-container-high disabled:text-on-surface-variant/50 disabled:shadow-none',
  secondary:
    'bg-surface-container text-on-surface hover:bg-surface-container-high active:scale-[0.985] disabled:opacity-50',
  outline:
    'border border-outline-variant bg-surface-container-lowest text-on-surface hover:bg-surface-container-low active:scale-[0.985] disabled:opacity-50',
  ghost:
    'text-on-surface-variant hover:bg-surface-container hover:text-on-surface disabled:opacity-50',
  danger:
    'bg-error text-on-error shadow-subtle hover:opacity-90 active:scale-[0.985] disabled:opacity-50',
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
  type = 'button',
  ...props
}: ButtonProps) {
  return (
    <button
      type={type}
      className={cn(
        'inline-flex items-center justify-center gap-1.5 font-medium transition-all duration-150 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:cursor-not-allowed',
        variantClasses[variant],
        sizeClasses[size],
        className,
      )}
      {...props}
    />
  );
}
