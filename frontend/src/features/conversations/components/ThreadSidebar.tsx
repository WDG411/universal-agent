// 负责会话导航、标题草稿和删除确认。持久化由外层回调完成。

import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import {  // 导入下方列出的共享依赖。
  BookOpen,  // 补全当前数据结构或表达式的这一项。
  Check,  // 补全当前数据结构或表达式的这一项。
  MessageSquare,  // 补全当前数据结构或表达式的这一项。
  Pencil,  // 补全当前数据结构或表达式的这一项。
  SquarePen,  // 补全当前数据结构或表达式的这一项。
  Trash2,  // 补全当前数据结构或表达式的这一项。
  X,  // 补全当前数据结构或表达式的这一项。
} from 'lucide-react';  // 使用这段固定文本、标签或类名。
import type { ChatThreadItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { BrandLogo } from '@/shared/components/ui/BrandLogo';  // 复用统一品牌标识。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';  // 引入 @/shared/components/ui/Dialog 提供的能力。
import { Input } from '@/shared/components/ui/Input';  // 引入 @/shared/components/ui/Input 提供的能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。
import { AccountMenu } from './AccountMenu';  // 引入 ./AccountMenu 提供的能力。

export type WorkspaceSection = 'chat' | 'knowledge';  // 定义 WorkspaceSection 所使用的字段或可选类型。

interface ThreadSidebarProps {  // 定义 ThreadSidebarProps 所使用的字段或可选类型。
  username: string;  // 提供 username 的值或类型约束。
  activeSection: WorkspaceSection;  // 提供 activeSection 的值或类型约束。
  knowledgeCount: number;  // 提供 knowledgeCount 的值或类型约束。
  threads: ChatThreadItem[];  // 提供 threads 的值或类型约束。
  activeThreadId?: string;  // 提供 activeThreadId 的值或类型约束。
  isLoading: boolean;  // 提供 isLoading 的值或类型约束。
  onSelectSection: (section: WorkspaceSection) => void;  // 将 onSelectSection 交给此控件处理交互。
  onSelectThread: (threadId: string) => void;  // 将 onSelectThread 交给此控件处理交互。
  onCreateThread: () => void;  // 将 onCreateThread 交给此控件处理交互。
  onRenameThread: (threadId: string, title: string) => void;  // 将 onRenameThread 交给此控件处理交互。
  onDeleteThread: (threadId: string) => void;  // 将 onDeleteThread 交给此控件处理交互。
  onOpenSettings: () => void;  // 将 onOpenSettings 交给此控件处理交互。
  onLogout: () => void;  // 将 onLogout 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function ThreadSidebar({  // 声明 ThreadSidebar 的调用入口及其输入约定。
  username,  // 补全当前数据结构或表达式的这一项。
  activeSection,  // 补全当前数据结构或表达式的这一项。
  knowledgeCount = 0,  // 提供 knowledgeCount 的值或类型约束。
  threads = [],  // 提供 threads 的值或类型约束。
  activeThreadId,  // 补全当前数据结构或表达式的这一项。
  isLoading,  // 补全当前数据结构或表达式的这一项。
  onSelectSection,  // 补全当前数据结构或表达式的这一项。
  onSelectThread,  // 补全当前数据结构或表达式的这一项。
  onCreateThread,  // 补全当前数据结构或表达式的这一项。
  onRenameThread,  // 补全当前数据结构或表达式的这一项。
  onDeleteThread,  // 补全当前数据结构或表达式的这一项。
  onOpenSettings,  // 补全当前数据结构或表达式的这一项。
  onLogout,  // 补全当前数据结构或表达式的这一项。
}: ThreadSidebarProps) {  // 补全当前数据结构或表达式的这一项。
  const [editingId, setEditingId] = useState<string | null>(null);  // 从 Hook 取得并跟踪 editingId。
  const [editingTitle, setEditingTitle] = useState('');  // 从 Hook 取得并跟踪 editingTitle。
  const [pendingDeleteThread, setPendingDeleteThread] = useState<ChatThreadItem | null>(null);  // 从 Hook 取得并跟踪 pendingDeleteThread。

  // 改名前把当前标题置入本地草稿，避免编辑中改变服务端缓存。
  function startEdit(thread: ChatThreadItem) {  // 声明 startEdit 的调用入口及其输入约定。
    setEditingId(thread.thread_id);  // 执行 setEditingId，更新或消费当前数据。
    setEditingTitle(thread.title);  // 执行 setEditingTitle，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。

  function submitEdit(threadId: string) {  // 声明 submitEdit 的调用入口及其输入约定。
    const trimmed = editingTitle.trim();  // 计算或保存 trimmed。
    if (trimmed) {  // 仅在当前条件满足时执行后续逻辑。
      onRenameThread(threadId, trimmed);  // 执行 onRenameThread，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
    setEditingId(null);  // 执行 setEditingId，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。


  return (  // 返回当前状态下的组件内容。
    <aside className="flex h-full w-[268px] shrink-0 flex-col border-r border-slate-200/85 bg-slate-50/90">{/* 渲染 aside 组件或元素。 */}
      <div className="flex h-14 items-center justify-between px-3.5">{/* 用容器组织本组内容和布局。 */}
        <div className="flex items-center gap-2.5">{/* 用容器组织本组内容和布局。 */}
          <BrandLogo size="xs" />
          <div className="leading-tight">
            <span className="block text-sm font-semibold tracking-tight text-slate-900">Learn Agent</span>
            <span className="block text-[10px] font-medium text-slate-400">Workbench</span>
          </div>
        </div>{/* 结束 div 对应的界面区域。 */}

        <Button /* 渲染 Button 组件或元素。 */
          size="icon" /* 提供 size 的值或类型约束。 */
          variant="ghost" /* 提供 variant 的值或类型约束。 */
          onClick={onCreateThread} /* 设置在用户点击时触发动作。 */
          title="新建会话" /* 设置用于标题或弹窗的简短名称。 */
          className="h-8 w-8 rounded-lg text-slate-500 hover:bg-slate-200/70 hover:text-slate-900" /* 记录保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <SquarePen className="h-4 w-4" />{/* 渲染 SquarePen 组件或元素。 */}
        </Button>{/* 结束 Button 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      {/* 一级工作区导航切换：对话 / 知识库 */}
      <div className="px-3 pb-2.5">{/* 用容器组织本组内容和布局。 */}
        <div className="grid grid-cols-2 rounded-xl bg-slate-200/70 p-1 text-xs font-medium">{/* 用容器组织本组内容和布局。 */}
          <button /* 显示可操作按钮。 */
            type="button" /* 设置声明控件语义或载荷类型。 */
            onClick={() => onSelectSection('chat')} /* 设置在用户点击时触发动作。 */
            className={cn(  // 设置保持组件基础样式并合并局部样式。
              'flex items-center justify-center gap-1.5 rounded-lg py-1.5 transition-all cursor-pointer',  // 使用这段固定文本、标签或类名。
              activeSection === 'chat'  // 补全当前数据结构或表达式的这一项。
                ? 'bg-white text-blue-700 shadow-[0_1px_3px_rgba(15,23,42,0.08)]'  // 补全当前数据结构或表达式的这一项。
                : 'text-slate-600 hover:text-slate-900',  // 补全当前数据结构或表达式的这一项。
            )} /* 结束或衔接当前声明、表达式或组件参数。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <MessageSquare className="h-3.5 w-3.5" />{/* 渲染 MessageSquare 组件或元素。 */}
            <span>对话</span>{/* 渲染行内文字或图标。 */}
          </button>{/* 结束 button 对应的界面区域。 */}
          <button /* 显示可操作按钮。 */
            type="button" /* 设置声明控件语义或载荷类型。 */
            onClick={() => onSelectSection('knowledge')} /* 设置在用户点击时触发动作。 */
            className={cn(  // 设置保持组件基础样式并合并局部样式。
              'flex items-center justify-center gap-1.5 rounded-lg py-1.5 transition-all cursor-pointer',  // 使用这段固定文本、标签或类名。
              activeSection === 'knowledge'  // 补全当前数据结构或表达式的这一项。
                ? 'bg-white text-blue-700 shadow-[0_1px_3px_rgba(15,23,42,0.08)]'  // 补全当前数据结构或表达式的这一项。
                : 'text-slate-600 hover:text-slate-900',  // 补全当前数据结构或表达式的这一项。
            )} /* 结束或衔接当前声明、表达式或组件参数。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <BookOpen className="h-3.5 w-3.5" />{/* 渲染 BookOpen 组件或元素。 */}
            <span>知识库</span>{/* 渲染行内文字或图标。 */}
            {knowledgeCount > 0 && (  // 补全当前数据结构或表达式的这一项。
              <span className={cn(
                'rounded-full px-1.5 text-[10px] font-semibold',
                activeSection === 'knowledge'
                  ? 'bg-blue-50 text-blue-600'
                  : 'bg-slate-300/65 text-slate-700',
              )}>{/* 渲染行内文字或图标。 */}
                {knowledgeCount}{/* 将表达式计算的值放入当前界面区域。 */}
              </span>  // 结束 span 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </button>{/* 结束 button 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <div className="px-3 pb-2">{/* 用容器组织本组内容和布局。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          onClick={onCreateThread} /* 设置在用户点击时触发动作。 */
          className="flex h-9 w-full items-center gap-2 rounded-xl border border-slate-200/90 bg-white px-3 text-xs font-medium text-slate-700 shadow-[0_1px_2px_rgba(15,23,42,0.04)] transition-all hover:border-blue-300/80 hover:bg-blue-50/40 hover:text-blue-700 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <SquarePen className="h-3.5 w-3.5 text-blue-600" />{/* 渲染 SquarePen 组件或元素。 */}
          <span>开启新对话</span>{/* 渲染行内文字或图标。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <div className="px-4 pt-2 pb-1.5 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">{/* 用容器组织本组内容和布局。 */}
        历史会话{/* 呈现当前控件的可见文本或子项。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <div className="flex-1 overflow-y-auto px-2.5 pb-3">{/* 用容器组织本组内容和布局。 */}
        {isLoading && (  // 补全当前数据结构或表达式的这一项。
          <div className="space-y-1.5 px-1 py-2">{/* 用容器组织本组内容和布局。 */}
            {[1, 2, 3].map((i) => (  // 补全当前数据结构或表达式的这一项。
              <div key={i} className="h-8 animate-pulse rounded-lg bg-zinc-200/60" />  // 用容器组织本组内容和布局。
            ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </div>  // 结束 div 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        {!isLoading && threads.length === 0 && (  // 补全当前数据结构或表达式的这一项。
          <div className="px-3 py-8 text-center text-xs text-zinc-400">暂无会话记录</div>  // 用容器组织本组内容和布局。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        <ul className="space-y-0.5">{/* 渲染 ul 组件或元素。 */}
          {threads.map((thread) => {  // 补全当前数据结构或表达式的这一项。
            const isActive = activeSection === 'chat' && thread.thread_id === activeThreadId;  // 计算或保存 isActive。
            const isEditing = editingId === thread.thread_id;  // 计算或保存 isEditing。

            return (  // 返回当前状态下的组件内容。
              <li /* 渲染 li 组件或元素。 */
                key={thread.thread_id} /* 设置保持列表项在刷新和排序后的身份。 */
                className={cn(  // 设置保持组件基础样式并合并局部样式。
                  'group relative flex items-center gap-1.5 rounded-xl px-2.5 py-2 text-[13px] transition-all',  // 使用这段固定文本、标签或类名。
                  isActive  // 补全当前数据结构或表达式的这一项。
                    ? 'bg-white font-medium text-slate-950 shadow-[0_1px_3px_rgba(15,23,42,0.06)] ring-1 ring-blue-500/20'  // 补全当前数据结构或表达式的这一项。
                    : 'text-slate-600 hover:bg-slate-200/55 hover:text-slate-900',  // 补全当前数据结构或表达式的这一项。
                )} /* 结束或衔接当前声明、表达式或组件参数。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                {isEditing ? (  // 补全当前数据结构或表达式的这一项。
                  <div className="flex flex-1 items-center gap-1">{/* 用容器组织本组内容和布局。 */}
                    <Input /* 渲染 Input 组件或元素。 */
                      value={editingTitle} /* 设置控件的当前值。 */
                      onChange={(e) => setEditingTitle(e.target.value)} /* 设置输入值变化时更新上层状态。 */
                      onKeyDown={(e) => {  // 将 onKeyDown 交给此控件处理交互。
                        if (e.nativeEvent.isComposing) return;  // 仅在当前条件满足时执行后续逻辑。
                        if (e.key === 'Enter') submitEdit(thread.thread_id);  // 仅在当前条件满足时执行后续逻辑。
                        if (e.key === 'Escape') setEditingId(null);  // 仅在当前条件满足时执行后续逻辑。
                      }} /* 结束或衔接当前声明、表达式或组件参数。 */
                      className="h-7 px-2 text-xs" /* 设置保持组件基础样式并合并局部样式。 */
                      autoFocus /* 补全当前数据结构或表达式的这一项。 */
                    />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    <Button /* 渲染 Button 组件或元素。 */
                      size="icon" /* 提供 size 的值或类型约束。 */
                      variant="ghost" /* 提供 variant 的值或类型约束。 */
                      className="h-6 w-6" /* 设置保持组件基础样式并合并局部样式。 */
                      onClick={() => submitEdit(thread.thread_id)} /* 设置在用户点击时触发动作。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <Check className="h-3.5 w-3.5" />{/* 渲染 Check 组件或元素。 */}
                    </Button>{/* 结束 Button 对应的界面区域。 */}
                    <Button /* 渲染 Button 组件或元素。 */
                      size="icon" /* 提供 size 的值或类型约束。 */
                      variant="ghost" /* 提供 variant 的值或类型约束。 */
                      className="h-6 w-6" /* 设置保持组件基础样式并合并局部样式。 */
                      onClick={() => setEditingId(null)} /* 设置在用户点击时触发动作。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <X className="h-3.5 w-3.5" />{/* 渲染 X 组件或元素。 */}
                    </Button>{/* 结束 Button 对应的界面区域。 */}
                  </div>  // 结束 div 对应的界面区域。
                ) : (  // 补全当前数据结构或表达式的这一项。
                  <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
                    <button /* 显示可操作按钮。 */
                      type="button" /* 设置声明控件语义或载荷类型。 */
                      onClick={() => onSelectThread(thread.thread_id)} /* 设置在用户点击时触发动作。 */
                      className="flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer" /* 设置保持组件基础样式并合并局部样式。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <MessageSquare /* 渲染 MessageSquare 组件或元素。 */
                        className={cn(  // 设置保持组件基础样式并合并局部样式。
                          'h-3.5 w-3.5 shrink-0 transition-colors',  // 使用这段固定文本、标签或类名。
                          isActive ? 'text-blue-600' : 'text-slate-400 group-hover:text-slate-600',  // 补全当前数据结构或表达式的这一项。
                        )} /* 结束或衔接当前声明、表达式或组件参数。 */
                      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <span className="truncate">{thread.title}</span>{/* 渲染行内文字或图标。 */}
                    </button>{/* 结束 button 对应的界面区域。 */}
                    <div /* 用容器组织本组内容和布局。 */
                      className={cn(  // 设置保持组件基础样式并合并局部样式。
                        'hidden items-center gap-0.5 pl-1 group-hover:flex',  // 使用这段固定文本、标签或类名。
                        isActive ? 'bg-white' : 'bg-slate-200/55',  // 补全当前数据结构或表达式的这一项。
                      )} /* 结束或衔接当前声明、表达式或组件参数。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <button /* 显示可操作按钮。 */
                        type="button" /* 设置声明控件语义或载荷类型。 */
                        title="重命名" /* 设置用于标题或弹窗的简短名称。 */
                        onClick={() => startEdit(thread)} /* 设置在用户点击时触发动作。 */
                        className="rounded-md p-1 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-800 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        <Pencil className="h-3 w-3" />{/* 渲染 Pencil 组件或元素。 */}
                      </button>{/* 结束 button 对应的界面区域。 */}
                      <button /* 显示可操作按钮。 */
                        type="button" /* 设置声明控件语义或载荷类型。 */
                        title="删除" /* 设置用于标题或弹窗的简短名称。 */
                        onClick={() => setPendingDeleteThread(thread)} /* 设置在用户点击时触发动作。 */
                        className="rounded-md p-1 text-slate-400 transition-colors hover:bg-red-50 hover:text-red-600 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        <Trash2 className="h-3 w-3" />{/* 渲染 Trash2 组件或元素。 */}
                      </button>{/* 结束 button 对应的界面区域。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}
                  </>  // 结束当前 JSX 片段。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </li>  // 结束 li 对应的界面区域。
            );  // 结束或衔接当前声明、表达式或组件参数。
          })}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </ul>{/* 结束 ul 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <div className="border-t border-slate-200/80 p-3">{/* 用容器组织本组内容和布局。 */}
        <AccountMenu username={username} onSettings={onOpenSettings} onLogout={onLogout} />{/* 渲染 AccountMenu 组件或元素。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
      <DialogRoot /* 渲染 DialogRoot 组件或元素。 */
        open={pendingDeleteThread !== null} /* 提供 open 的值或类型约束。 */
        onOpenChange={(open) => {  // 设置同步弹出层的打开或关闭状态。
          if (!open) setPendingDeleteThread(null);  // 仅在当前条件满足时执行后续逻辑。
        }} /* 结束或衔接当前声明、表达式或组件参数。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <DialogContent /* 渲染 DialogContent 组件或元素。 */
          title="确认删除会话" /* 设置用于标题或弹窗的简短名称。 */
          description={  // 设置补充控件或业务信息的说明。
            pendingDeleteThread  // 补全当前数据结构或表达式的这一项。
              ? `删除后将永久清空会话「${pendingDeleteThread.title}」及其历史记忆，此操作不可撤销。`  // 补全当前数据结构或表达式的这一项。
              : undefined  // 补全当前数据结构或表达式的这一项。
          } /* 结束或衔接当前声明、表达式或组件参数。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <div className="flex justify-end gap-2 pt-2">{/* 用容器组织本组内容和布局。 */}
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteThread(null)}>{/* 渲染 Button 组件或元素。 */}
              取消{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
            <Button /* 渲染 Button 组件或元素。 */
              size="sm" /* 提供 size 的值或类型约束。 */
              className="bg-red-600 text-white hover:bg-red-700" /* 记录保持组件基础样式并合并局部样式。 */
              onClick={() => {  // 设置在用户点击时触发动作。
                if (!pendingDeleteThread) return;  // 仅在当前条件满足时执行后续逻辑。
                const targetId = pendingDeleteThread.thread_id;  // 计算或保存 targetId。
                setPendingDeleteThread(null);  // 执行 setPendingDeleteThread，更新或消费当前数据。
                onDeleteThread(targetId);  // 执行 onDeleteThread，更新或消费当前数据。
              }} /* 结束或衔接当前声明、表达式或组件参数。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              确认删除{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </DialogContent>{/* 结束 DialogContent 对应的界面区域。 */}
      </DialogRoot>{/* 结束 DialogRoot 对应的界面区域。 */}
    </aside>  // 结束 aside 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
