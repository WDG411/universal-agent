// 菜单由 Radix 管理焦点、Escape 和外部点击。回调由工作台决定去控制台、通用设置还是退出。

import * as Popover from '@radix-ui/react-popover';
import { LogOut, Settings, Shield, SlidersHorizontal } from 'lucide-react';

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
          aria-label={`打开 ${username} 的账户与通用菜单`}
          className="flex w-full cursor-pointer items-center justify-between gap-2 rounded-xl px-1.5 py-1 text-left transition-colors hover:bg-[#F1F5F9] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30"
        >
          <span className="flex min-w-0 items-center gap-2.5">
            <span
              aria-hidden="true"
              className="font-headline grid size-8 shrink-0 place-items-center rounded-full bg-[#DBEAFE] text-xs font-semibold text-[#1D4ED8]"
            >
              {initial}
            </span>
            <span className="min-w-0 truncate text-xs font-medium text-[#0F172A]">{username}</span>
          </span>
          <span className="inline-flex size-8 shrink-0 items-center justify-center rounded-full text-[#475569] transition-colors hover:bg-[#E2E8F0]/60 hover:text-[#0F172A]">
            <Settings aria-hidden="true" className="size-4" />
          </span>
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          side="top"
          align="start"
          sideOffset={8}
          aria-label="账户与通用菜单"
          className="z-50 w-56 rounded-2xl border border-[#E2E8F0]/80 bg-white/95 p-2 shadow-[0_12px_32px_rgba(15,23,42,0.10)] backdrop-blur-md"
        >
          {onConsole && (
            <Popover.Close asChild>
              <button
                type="button"
                onClick={onConsole}
                className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium text-[#0F172A] transition-colors duration-150 hover:bg-[#DBEAFE]/70 hover:text-[#1D4ED8] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30"
              >
                <span className="flex items-center gap-3">
                  <Shield aria-hidden="true" className="size-4" />
                  <span>控制台</span>
                </span>
              </button>
            </Popover.Close>
          )}
          <Popover.Close asChild>
            <button
              type="button"
              onClick={onSettings}
              className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium text-[#0F172A] transition-colors duration-150 hover:bg-[#DBEAFE]/70 hover:text-[#1D4ED8] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30"
            >
              <span className="flex items-center gap-3">
                <SlidersHorizontal aria-hidden="true" className="size-4" />
                <span>通用</span>
              </span>
            </button>
          </Popover.Close>
          <div className="mx-1.5 my-1.5 border-t border-[#E2E8F0]/70" role="separator" />
          <Popover.Close asChild>
            <button
              type="button"
              onClick={onLogout}
              className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium text-[#DC2626] transition-colors duration-150 hover:bg-[#FEE2E2]/45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#DC2626]/30"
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
