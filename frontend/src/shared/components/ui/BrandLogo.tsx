// 统一的品牌徽标组件，在登录页、侧边栏、空状态与加载页复用。

import brandLogoImg from '@/assets/brand-logo.png';
import { cn } from '@/shared/lib/cn';

type BrandLogoSize = 'xs' | 'sm' | 'md' | 'lg';
type BrandLogoVariant = 'brand' | 'subtle';

interface BrandLogoProps {
  size?: BrandLogoSize;
  variant?: BrandLogoVariant;
  className?: string;
}

const containerSize: Record<BrandLogoSize, string> = {
  xs: 'h-7 w-7 rounded-full',
  sm: 'h-8 w-8 rounded-full',
  md: 'h-10 w-10 rounded-2xl',
  lg: 'h-12 w-12 rounded-2xl',
};

export function BrandLogo({ size = 'md', variant = 'brand', className }: BrandLogoProps) {
  return (
    <div
      aria-hidden="true"
      className={cn(
        'relative inline-flex shrink-0 items-center justify-center overflow-hidden border border-outline-variant select-none',
        containerSize[size],
        variant === 'brand'
          ? 'bg-[#F2EFE0] shadow-subtle'
          : 'bg-[#F2EFE0]/90 opacity-95',
        className,
      )}
    >
      <img
        src={brandLogoImg}
        alt=""
        draggable={false}
        className="h-full w-full object-cover"
      />
    </div>
  );
}
