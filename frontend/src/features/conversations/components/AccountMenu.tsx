// 账户入口菜单：由 Radix 管理焦点与关闭，使用暖纸面/暖炭黑令牌。

import * as Popover from '@radix-ui/react-popover';
import { LogOut, Settings, ShieldCheck, SlidersHorizontal } from 'lucide-react';

interface AccountMenuProps {
  username: string;
  onConsole?: () => void;
  onSettings: () => void;
  onLogout: () => void;
}

export function AccountMenu({ username, onConsole, onSettings, onLogout }: AccountMenuProps) {
  const initial = Array.from(username.trim())[0]?.toUpperCase() ?? '?';
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <button
          type="button"
          aria-label={`打开 ${username} 的账户与设置菜单`}
          className="flex w-full cursor-pointer items-center justify-between gap-2 rounded-xl px-1.5 py-1 text-left transition-colors hover:bg-surface-container focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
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
          <span className="inline-flex size-8 shrink-0 items-center justify-center rounded-full text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface">
            <Settings aria-hidden="true" className="size-4" />
          </span>
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          side="top"
          align="start"
          sideOffset={8}
          aria-label="账户与设置菜单"
          className="z-50 w-56 rounded-2xl border border-outline-variant bg-surface-container-lowest/95 p-2 shadow-float backdrop-blur-md dark:bg-surface-container-low/95"
        >
          <Popover.Close asChild>
            <button
              type="button"
              onClick={onSettings}
              className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium text-on-surface transition-colors duration-150 hover:bg-primary/10 hover:text-primary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
            >
              <span className="flex items-center gap-3">
                <SlidersHorizontal aria-hidden="true" className="size-4" />
                <span>设置</span>
              </span>
            </button>
          </Popover.Close>
          {onConsole && (
            <Popover.Close asChild>
              <button
                type="button"
                onClick={onConsole}
                className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium text-on-surface transition-colors duration-150 hover:bg-primary/10 hover:text-primary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
              >
                <span className="flex items-center gap-3">
                  <ShieldCheck aria-hidden="true" className="size-4" />
                  <span>系统控制台</span>
                </span>
              </button>
            </Popover.Close>
          )}
          <div className="mx-1.5 my-1.5 border-t border-outline-variant" role="separator" />
          <Popover.Close asChild>
            <button
              type="button"
              onClick={onLogout}
              className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium text-error transition-colors duration-150 hover:bg-error-container/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-error/30"
            >
              <span className="flex items-center gap-3">
                <LogOut aria-hidden="true" className="size-4" />
                <span>退出登录</span>
              </span>
            </button>
          </Popover.Close>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
