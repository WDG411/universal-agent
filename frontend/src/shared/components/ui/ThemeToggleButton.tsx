// 全站统一主题切换按钮（浅色暖羊皮纸 <-> 深色暖炭黑）。

import { Moon, Sun } from 'lucide-react';
import { cn } from '@/shared/lib/cn';
import { useThemeStore } from '@/shared/lib/theme';

interface ThemeToggleButtonProps {
  className?: string;
}

export function ThemeToggleButton({ className }: ThemeToggleButtonProps) {
  const resolved = useThemeStore((s) => s.resolved);
  const toggleTheme = useThemeStore((s) => s.toggleTheme);
  const isDark = resolved === 'dark';

  return (
    <button
      type="button"
      onClick={toggleTheme}
      aria-label={isDark ? '切换至浅色模式' : '切换至深色模式'}
      title={isDark ? '切换浅色模式' : '切换深色模式'}
      className={cn(
        'inline-flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-full border border-outline-variant/70 bg-surface-container-low text-on-surface-variant transition-colors duration-150 hover:bg-surface-container-high hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30',
        className,
      )}
    >
      {isDark ? (
        <Sun aria-hidden="true" className="size-4" />
      ) : (
        <Moon aria-hidden="true" className="size-4" />
      )}
    </button>
  );
}
