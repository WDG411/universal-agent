// 菜单由 Radix 管理焦点、Escape 和外部点击。回调由工作台决定去设置还是退出。

import * as Popover from '@radix-ui/react-popover';
import { ChevronUp, LogOut, Settings2 } from 'lucide-react';

interface AccountMenuProps {
  // 没有上传头像时，以用户名的首个字符作为可识别的本地头像。
  username: string;
  onSettings: () => void;
  onLogout: () => void;
}

export function AccountMenu({ username, onSettings, onLogout }: AccountMenuProps) {
  const initial = Array.from(username.trim())[0]?.toUpperCase() ?? '?';
  return (
    <Popover.Root>
      {/* 头像和用户名都位于同一个可聚焦按钮内，整块区域都打开菜单。 */}
      <Popover.Trigger asChild>
        <button
          type="button"
          aria-label={`打开 ${username} 的账户菜单`}
          className="flex w-full items-center gap-2.5 rounded-xl px-2 py-2 text-left transition hover:bg-slate-200/65 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/35 cursor-pointer"
        >
          <span
            aria-hidden="true"
            className="grid h-8 w-8 shrink-0 place-items-center rounded-full bg-gradient-to-br from-blue-600 to-indigo-600 text-xs font-semibold text-white shadow-[0_2px_8px_rgba(37,99,235,0.28)]"
          >
            {initial}
          </span>
          <span className="min-w-0 flex-1 truncate text-xs font-medium text-slate-800">{username}</span>
          <ChevronUp aria-hidden="true" className="h-4 w-4 text-slate-400" />
        </button>
      </Popover.Trigger>
      {/* Portal 避免受侧栏滚动和裁剪影响。菜单从底部账户按钮向上展开。 */}
      <Popover.Portal>
        <Popover.Content
          side="top"
          align="start"
          sideOffset={8}
          aria-label="账户菜单"
          className="z-50 w-56 rounded-xl border border-slate-200/90 bg-white p-1.5 shadow-[0_14px_36px_rgba(15,23,42,0.12)]"
        >
          <Popover.Close asChild>
            <button
              type="button"
              onClick={onSettings}
              className="flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm text-slate-700 transition-colors hover:bg-slate-100 hover:text-slate-950 focus-visible:bg-slate-100 cursor-pointer"
            >
              <Settings2 aria-hidden="true" className="h-4 w-4 text-slate-500" />
              <span>工作台设置</span>
            </button>
          </Popover.Close>
          <div className="my-1 border-t border-slate-100" />
          <Popover.Close asChild>
            <button
              type="button"
              onClick={onLogout}
              className="flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm text-red-600 transition-colors hover:bg-red-50 focus-visible:bg-red-50 cursor-pointer"
            >
              <LogOut aria-hidden="true" className="h-4 w-4 text-red-500" />
              <span>退出登录</span>
            </button>
          </Popover.Close>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
