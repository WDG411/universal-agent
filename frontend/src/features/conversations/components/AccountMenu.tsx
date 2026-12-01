// 菜单由 Radix 管理焦点、Escape 和外部点击。回调由工作台决定去设置还是退出。

import * as Popover from '@radix-ui/react-popover';  // 借用无障碍控件基元及其交互语义。
import { ChevronUp, LogOut, Settings2 } from 'lucide-react';  // 使用轻量图标表达操作。

interface AccountMenuProps {  // 定义 AccountMenuProps 所使用的字段或可选类型。
  // 没有上传头像时，以用户名的首个字符作为可识别的本地头像。
  username: string;  // 提供 username 的值或类型约束。
  onSettings: () => void;  // 将 onSettings 交给此控件处理交互。
  onLogout: () => void;  // 将 onLogout 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

const itemClass = 'flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm text-zinc-800 hover:bg-zinc-100 focus-visible:bg-zinc-100';  // 计算或保存 itemClass。

export function AccountMenu({ username, onSettings, onLogout }: AccountMenuProps) {  // 声明 AccountMenu 的调用入口及其输入约定。
  const initial = Array.from(username.trim())[0]?.toUpperCase() ?? '?';  // 计算或保存 initial。
  return (  // 返回当前状态下的组件内容。
    <Popover.Root>{/* 渲染 Popover.Root 组件或元素。 */}
      {/* 头像和用户名都位于同一个可聚焦按钮内，整块区域都打开菜单。 */}
      <Popover.Trigger asChild>{/* 渲染 Popover.Trigger 组件或元素。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          aria-label={`打开 ${username} 的账户菜单`} /* 设置向辅助技术提供控件的可读名称。 */
          className="flex w-full items-center gap-2.5 rounded-xl px-2 py-2 text-left transition hover:bg-zinc-200/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-zinc-500" /* 记录保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <span aria-hidden="true" className="grid h-8 w-8 shrink-0 place-items-center rounded-full bg-zinc-800 text-xs font-semibold text-white">{/* 渲染行内文字或图标。 */}
            {initial}{/* 将表达式计算的值放入当前界面区域。 */}
          </span>{/* 结束 span 对应的界面区域。 */}
          <span className="min-w-0 flex-1 truncate text-xs font-medium text-zinc-800">{username}</span>{/* 渲染行内文字或图标。 */}
          <ChevronUp aria-hidden="true" className="h-4 w-4 text-zinc-500" />{/* 渲染 ChevronUp 组件或元素。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
      </Popover.Trigger>{/* 结束 Popover.Trigger 对应的界面区域。 */}
      {/* Portal 避免受侧栏滚动和裁剪影响。菜单从底部账户按钮向上展开。 */}
      <Popover.Portal>{/* 渲染 Popover.Portal 组件或元素。 */}
        <Popover.Content side="top" align="start" sideOffset={8} aria-label="账户菜单" className="z-50 w-56 rounded-xl border border-zinc-200 bg-white p-1.5 shadow-lg">{/* 渲染 Popover.Content 组件或元素。 */}
          <Popover.Close asChild>{/* 渲染 Popover.Close 组件或元素。 */}
            <button type="button" onClick={onSettings} className={itemClass}>{/* 显示可操作按钮。 */}
              <Settings2 aria-hidden="true" className="h-4 w-4 text-zinc-500" /> 设置{/* 渲染 Settings2 组件或元素。 */}
            </button>{/* 结束 button 对应的界面区域。 */}
          </Popover.Close>{/* 结束 Popover.Close 对应的界面区域。 */}
          <Popover.Close asChild>{/* 渲染 Popover.Close 组件或元素。 */}
            <button type="button" onClick={onLogout} className={itemClass}>{/* 显示可操作按钮。 */}
              <LogOut aria-hidden="true" className="h-4 w-4 text-zinc-500" /> 退出登录{/* 渲染 LogOut 组件或元素。 */}
            </button>{/* 结束 button 对应的界面区域。 */}
          </Popover.Close>{/* 结束 Popover.Close 对应的界面区域。 */}
        </Popover.Content>{/* 结束 Popover.Content 对应的界面区域。 */}
      </Popover.Portal>{/* 结束 Popover.Portal 对应的界面区域。 */}
    </Popover.Root>  // 结束 Popover.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
