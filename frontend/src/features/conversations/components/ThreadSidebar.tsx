// 负责会话导航、置顶、标题草稿和删除确认，兼容桌面固定侧栏与移动端抽屉关闭交互。

import { useState } from 'react';
import {
  BookOpen,
  Check,
  MessageSquare,
  Pencil,
  Pin,
  PinOff,
  Plus,
  Search,
  Trash2,
  X,
} from 'lucide-react';
import type { ChatThreadItem } from '@/protocol/api';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import { AccountMenu } from './AccountMenu';

export type WorkspaceSection = 'chat' | 'knowledge';

interface ThreadSidebarProps {
  username: string;
  activeSection: WorkspaceSection;
  threads: ChatThreadItem[];
  activeThreadId?: string;
  isLoading: boolean;
  onSelectSection: (section: WorkspaceSection) => void;
  onSelectThread: (threadId: string) => void;
  onCreateThread: () => void;
  onRenameThread: (threadId: string, title: string) => void;
  onPinThread: (threadId: string, pinned: boolean) => void;
  onDeleteThread: (threadId: string) => void;
  onOpenConsole?: () => void;
  onOpenSettings: () => void;
  onLogout: () => void;
  onClose?: () => void;
  className?: string;
}

export function ThreadSidebar({
  username,
  activeSection,
  threads = [],
  activeThreadId,
  isLoading,
  onSelectSection,
  onSelectThread,
  onCreateThread,
  onRenameThread,
  onPinThread,
  onDeleteThread,
  onOpenConsole,
  onOpenSettings,
  onLogout,
  onClose,
  className,
}: ThreadSidebarProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState('');
  const [pendingDeleteThread, setPendingDeleteThread] = useState<ChatThreadItem | null>(null);
  const [searchQuery, setSearchQuery] = useState('');

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const visibleThreads = normalizedQuery
    ? threads.filter((t) => t.title.toLowerCase().includes(normalizedQuery))
    : threads;

  function startEdit(thread: ChatThreadItem) {
    setEditingId(thread.thread_id);
    setEditingTitle(thread.title);
  }

  function submitEdit(threadId: string) {
    const trimmed = editingTitle.trim();
    if (trimmed) {
      onRenameThread(threadId, trimmed);
    }
    setEditingId(null);
  }

  return (
    <aside
      className={cn(
        'flex h-full w-[264px] shrink-0 flex-col border-r border-[#E2E8F0] bg-[#F8FAFC]',
        className,
      )}
    >
      {/* 品牌顶栏 */}
      <div className="flex h-14 shrink-0 items-center justify-between border-b border-[#E2E8F0] px-4">
        <div className="flex items-center gap-2.5">
          <BrandLogo size="xs" />
          <span className="font-headline text-[15px] font-semibold tracking-tight text-[#0F172A]">
            Universal Agent
          </span>
        </div>
        {onClose && (
          <button
            type="button"
            aria-label="关闭侧栏"
            onClick={onClose}
            className="inline-flex size-8 cursor-pointer items-center justify-center rounded-lg text-[#475569] transition-colors hover:bg-[#F1F5F9] hover:text-[#0F172A] md:hidden"
          >
            <X aria-hidden="true" className="size-4" />
          </button>
        )}
      </div>

      {/* 主操作：开启新对话 */}
      <div className="p-3">
        <button
          type="button"
          onClick={onCreateThread}
          className="inline-flex h-9 w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-[#1D4ED8] px-4 text-[13px] font-medium text-white transition-colors duration-150 hover:bg-[#2563EB] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30"
        >
          <Plus className="size-4" />
          <span>开启新对话</span>
        </button>
      </div>

      {/* 一级工作区滑动胶囊切换：对话 / 知识库 */}
      <div className="px-3 pb-3">
        <div
          role="tablist"
          aria-label="工作区切换"
          className="relative grid grid-cols-2 gap-1 rounded-full bg-[#F1F5F9] p-1"
        >
          <span
            aria-hidden="true"
            className={cn(
              'pointer-events-none absolute inset-y-1 left-1 w-[calc(50%-0.25rem)] rounded-full bg-white shadow-sm transition-transform duration-200 ease-out',
              activeSection === 'knowledge' && 'translate-x-full',
            )}
          />
          <button
            role="tab"
            type="button"
            aria-selected={activeSection === 'chat'}
            onClick={() => onSelectSection('chat')}
            className={cn(
              'relative z-10 flex cursor-pointer items-center justify-center gap-1.5 rounded-full py-1.5 text-xs font-medium transition-colors duration-200',
              activeSection === 'chat' ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#0F172A]',
            )}
          >
            <MessageSquare className="size-3.5" />
            <span>对话</span>
          </button>
          <button
            role="tab"
            type="button"
            aria-selected={activeSection === 'knowledge'}
            onClick={() => onSelectSection('knowledge')}
            className={cn(
              'relative z-10 flex cursor-pointer items-center justify-center gap-1.5 rounded-full py-1.5 text-xs font-medium transition-colors duration-200',
              activeSection === 'knowledge' ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#0F172A]',
            )}
          >
            <BookOpen className="size-3.5" />
            <span>知识库</span>
          </button>
        </div>
      </div>

      {/* 历史会话标题与筛选 */}
      <div className="flex items-center px-4 pb-2">
        <span className="text-[11px] font-medium text-[#475569]">历史会话</span>
      </div>

      {threads.length > 0 && (
        <div className="px-3 pb-2">
          <label className="relative flex items-center">
            <Search className="pointer-events-none absolute left-3 size-3.5 text-[#64748B]" />
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="筛选历史会话…"
              aria-label="筛选历史会话"
              className="h-8 w-full rounded-full border-0 bg-[#F1F5F9] pr-3 pl-8.5 text-[13px] text-[#0F172A] placeholder:text-[#64748B] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/25"
            />
          </label>
        </div>
      )}

      <nav aria-label="历史会话列表" className="flex-1 overflow-y-auto px-2 pb-3">
        {isLoading && (
          <div className="space-y-1.5 px-1 py-2">
            {[1, 2, 3].map((i) => (
              <div key={i} className="h-8 animate-pulse rounded-xl bg-[#E2E8F0]/60" />
            ))}
          </div>
        )}

        {!isLoading && visibleThreads.length === 0 && (
          <div className="px-3 py-8 text-center text-xs text-[#64748B]">
            {normalizedQuery ? '未找到匹配会话' : '暂无会话记录'}
          </div>
        )}

        <ul className="flex flex-col gap-1">
          {visibleThreads.map((thread) => {
            const isActive = activeSection === 'chat' && thread.thread_id === activeThreadId;
            const isEditing = editingId === thread.thread_id;
            const isPinned = Boolean(thread.is_pinned);

            return (
              <li
                key={thread.thread_id}
                className={cn(
                  'group flex items-center rounded-xl transition-colors duration-150',
                  isActive
                    ? 'bg-[#DBEAFE] text-[#0F172A]'
                    : 'text-[#475569] hover:bg-[#F1F5F9] hover:text-[#0F172A]',
                )}
              >
                {isEditing ? (
                  <div className="flex flex-1 items-center gap-1 px-2 py-1">
                    <Input
                      value={editingTitle}
                      onChange={(e) => setEditingTitle(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === 'Enter') submitEdit(thread.thread_id);
                        if (e.key === 'Escape') setEditingId(null);
                      }}
                      className="h-7 px-2 text-xs"
                      autoFocus
                    />
                    <Button
                      size="icon"
                      variant="ghost"
                      className="h-6 w-6"
                      onClick={() => submitEdit(thread.thread_id)}
                    >
                      <Check className="h-3.5 w-3.5" />
                    </Button>
                    <Button
                      size="icon"
                      variant="ghost"
                      className="h-6 w-6"
                      onClick={() => setEditingId(null)}
                    >
                      <X className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                ) : (
                  <>
                    <button
                      type="button"
                      onClick={() => onSelectThread(thread.thread_id)}
                      className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 px-3 py-2 text-left focus:outline-none"
                    >
                      {isPinned ? (
                        <Pin
                          className="size-3.5 shrink-0 text-[#1D4ED8]"
                          aria-label="已置顶"
                        />
                      ) : (
                        <MessageSquare
                          className={cn(
                            'size-3.5 shrink-0',
                            isActive ? 'text-[#1D4ED8]' : 'text-[#64748B]',
                          )}
                        />
                      )}
                      <span
                        className={cn(
                          'truncate text-[13px]',
                          isActive ? 'font-medium text-[#0F172A]' : 'font-normal',
                        )}
                      >
                        {thread.title}
                      </span>
                    </button>
                    <div className="flex shrink-0 items-center gap-0.5 pr-1.5 opacity-100 transition-opacity duration-150 md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100">
                      <button
                        type="button"
                        title={isPinned ? '取消置顶' : '置顶'}
                        aria-label={isPinned ? `取消置顶 ${thread.title}` : `置顶 ${thread.title}`}
                        onClick={() => onPinThread(thread.thread_id, !isPinned)}
                        className={cn(
                          'inline-flex size-6 cursor-pointer items-center justify-center rounded-md hover:bg-white',
                          isPinned ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#1D4ED8]',
                        )}
                      >
                        {isPinned ? <PinOff className="size-3" /> : <Pin className="size-3" />}
                      </button>
                      <button
                        type="button"
                        title="重命名"
                        onClick={() => startEdit(thread)}
                        className="inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-[#475569] hover:bg-white hover:text-[#1D4ED8]"
                      >
                        <Pencil className="size-3" />
                      </button>
                      <button
                        type="button"
                        title="删除"
                        onClick={() => setPendingDeleteThread(thread)}
                        className="inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-[#475569] hover:bg-white hover:text-[#DC2626]"
                      >
                        <Trash2 className="size-3" />
                      </button>
                    </div>
                  </>
                )}
              </li>
            );
          })}
        </ul>
      </nav>

      <div className="border-t border-[#E2E8F0] p-3">
        <AccountMenu username={username} onConsole={onOpenConsole} onSettings={onOpenSettings} onLogout={onLogout} />
      </div>

      <DialogRoot
        open={pendingDeleteThread !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDeleteThread(null);
        }}
      >
        <DialogContent
          title="确认删除会话"
          description={
            pendingDeleteThread
              ? `删除后将永久清空会话「${pendingDeleteThread.title}」及其历史记忆，此操作不可撤销`
              : undefined
          }
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteThread(null)}>
              取消
            </Button>
            <Button
              size="sm"
              variant="danger"
              onClick={() => {
                if (!pendingDeleteThread) return;
                const targetId = pendingDeleteThread.thread_id;
                setPendingDeleteThread(null);
                onDeleteThread(targetId);
              }}
            >
              确认删除
            </Button>
          </div>
        </DialogContent>
      </DialogRoot>
    </aside>
  );
}
