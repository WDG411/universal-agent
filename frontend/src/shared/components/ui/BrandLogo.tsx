// 统一的矢量品牌徽标，在登录页、侧边栏、空状态与加载页复用。

import { cn } from '@/shared/lib/cn';

type BrandLogoSize = 'xs' | 'sm' | 'md' | 'lg';
type BrandLogoVariant = 'brand' | 'subtle';

interface BrandLogoProps {
  size?: BrandLogoSize;
  variant?: BrandLogoVariant;
  className?: string;
}

const containerSize: Record<BrandLogoSize, string> = {
  xs: 'h-7 w-7 rounded-lg',
  sm: 'h-8 w-8 rounded-xl',
  md: 'h-10 w-10 rounded-xl',
  lg: 'h-12 w-12 rounded-2xl',
};

const iconSize: Record<BrandLogoSize, string> = {
  xs: 'h-4 w-4',
  sm: 'h-4.5 w-4.5',
  md: 'h-5 w-5',
  lg: 'h-6 w-6',
};

export function BrandLogo({ size = 'md', variant = 'brand', className }: BrandLogoProps) {
  return (
    <div
      aria-hidden="true"
      className={cn(
        'relative inline-flex shrink-0 items-center justify-center overflow-hidden select-none',
        containerSize[size],
        variant === 'brand'
          ? 'bg-gradient-to-br from-blue-600 via-indigo-600 to-violet-600 text-white shadow-[0_6px_18px_rgba(37,99,235,0.28)] ring-1 ring-white/20'
          : 'border border-slate-200/90 bg-white text-blue-600 shadow-[0_2px_8px_rgba(15,23,42,0.06)]',
        className,
      )}
    >
      {variant === 'brand' && (
        <span className="pointer-events-none absolute inset-0 bg-[radial-gradient(circle_at_25%_20%,rgba(255,255,255,0.34),transparent_58%)]" />
      )}
      <svg
        viewBox="0 0 24 24"
        fill="none"
        className={cn('relative z-10', iconSize[size])}
        xmlns="http://www.w3.org/2000/svg"
      >
        {/* 几何星棱与轨道环，象征智能体路由编排与知识节点连接 */}
        <path
          d="M12 3.2L14.45 9.55L20.8 12L14.45 14.45L12 20.8L9.55 14.45L3.2 12L9.55 9.55L12 3.2Z"
          fill="currentColor"
        />
        <circle cx="18.2" cy="5.8" r="1.45" fill="currentColor" fillOpacity="0.82" />
        <circle cx="5.8" cy="18.2" r="1.1" fill="currentColor" fillOpacity="0.65" />
      </svg>
    </div>
  );
}
