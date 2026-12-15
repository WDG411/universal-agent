// 侧边栏底部账户与设置入口：点击头像区域直接进入统一设置页。

import { Settings } from 'lucide-react';

interface AccountMenuProps {
  username: string;
  onSettings: () => void;
}

export function AccountMenu({ username, onSettings }: AccountMenuProps) {
  const initial = Array.from(username.trim())[0]?.toUpperCase() ?? '?';
  return (
    <button
      type="button"
      onClick={onSettings}
      aria-label={`进入 ${username} 的设置页面`}
      title="前往设置"
      className="group flex w-full cursor-pointer items-center justify-between gap-2 rounded-xl px-1.5 py-1 text-left transition-colors hover:bg-surface-container focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
    >
      <span className="flex min-w-0 items-center gap-2.5">
        <span
          aria-hidden="true"
          className="font-headline grid size-8 shrink-0 place-items-center rounded-full bg-primary/15 text-xs font-semibold text-primary"
        >
          {initial}
        </span>
        <span className="min-w-0 truncate text-xs font-medium text-on-surface">{username}</span>
      </span>
      <span className="inline-flex size-8 shrink-0 items-center justify-center rounded-full text-on-surface-variant transition-colors group-hover:text-on-surface">
        <Settings aria-hidden="true" className="size-4" />
      </span>
    </button>
  );
}
