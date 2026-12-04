// 负责会话导航、标题草稿和删除确认。持久化由外层回调完成。

import { useState } from 'react';
import {
  BookOpen,
  Check,
  MessageSquare,
  Pencil,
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
  onDeleteThread: (threadId: string) => void;
  onOpenSettings: () => void;
  onLogout: () => void;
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
  onDeleteThread,
  onOpenSettings,
  onLogout,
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
    <aside className="flex h-full w-[264px] shrink-0 flex-col border-r border-slate-200/85 bg-[#f8fafc]">
      {/* 品牌顶栏 */}
      <div className="flex h-14 shrink-0 items-center justify-between px-4">
        <div className="flex items-center gap-2.5">
          <BrandLogo size="xs" />
          <div className="flex items-center gap-1.5">
            <span className="text-sm font-semibold tracking-tight text-slate-950">Learn Agent</span>
            <span className="rounded border border-slate-200/90 bg-white px-1.5 py-0.5 font-mono text-[9px] font-medium text-slate-500">
              Studio
            </span>
          </div>
        </div>
      </div>

      {/* 主操作：新建会话 */}
      <div className="px-3 pb-2.5">
        <button
          type="button"
          onClick={onCreateThread}
          className="flex h-9 w-full cursor-pointer items-center justify-center gap-1.5 rounded-lg bg-slate-950 px-3 text-xs font-medium text-white shadow-[0_1px_2px_rgba(15,23,42,0.12)] transition-colors hover:bg-slate-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-slate-900/30"
        >
          <Plus className="size-3.5" />
          <span>开启新对话</span>
        </button>
      </div>

      {/* 一级工作区导航切换：对话 / 知识库 */}
      <div className="px-3 pb-3">
        <div className="grid grid-cols-2 rounded-lg border border-slate-200/80 bg-slate-100/80 p-0.5 text-xs font-medium">
          <button
            type="button"
            onClick={() => onSelectSection('chat')}
            className={cn(
              'flex cursor-pointer items-center justify-center gap-1.5 rounded-md py-1.5 transition-all',
              activeSection === 'chat'
                ? 'bg-white text-slate-950 shadow-[0_1px_2px_rgba(15,23,42,0.08)]'
                : 'text-slate-500 hover:text-slate-900',
            )}
          >
            <MessageSquare className="size-3.5" />
            <span>对话</span>
          </button>
          <button
            type="button"
            onClick={() => onSelectSection('knowledge')}
            className={cn(
              'flex cursor-pointer items-center justify-center gap-1.5 rounded-md py-1.5 transition-all',
              activeSection === 'knowledge'
                ? 'bg-white text-slate-950 shadow-[0_1px_2px_rgba(15,23,42,0.08)]'
                : 'text-slate-500 hover:text-slate-900',
            )}
          >
            <BookOpen className="size-3.5" />
            <span>知识库</span>
          </button>
        </div>
      </div>

      {/* 历史会话标题与搜索 */}
      <div className="flex items-center justify-between px-4 pt-1 pb-1.5">
        <span className="text-[11px] font-medium text-slate-400">历史会话</span>
        {threads.length > 0 && (
          <span className="font-mono text-[10px] text-slate-400">{threads.length}</span>
        )}
      </div>

      {threads.length > 5 && (
        <div className="px-3 pb-2">
          <div className="relative">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-slate-400" />
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="筛选历史会话…"
              aria-label="筛选历史会话"
              className="h-8 w-full rounded-lg border border-slate-200/90 bg-white pr-2.5 pl-8 text-xs text-slate-800 outline-none placeholder:text-slate-400 focus:border-slate-400"
            />
          </div>
        </div>
      )}

      <div className="flex-1 overflow-y-auto px-2.5 pb-3">
        {isLoading && (
          <div className="space-y-1.5 px-1 py-2">
            {[1, 2, 3].map((i) => (
              <div key={i} className="h-8 animate-pulse rounded-lg bg-slate-200/60" />
            ))}
          </div>
        )}

        {!isLoading && visibleThreads.length === 0 && (
          <div className="px-3 py-8 text-center text-xs text-slate-400">
            {normalizedQuery ? '未找到匹配会话' : '暂无会话记录'}
          </div>
        )}

        <ul className="space-y-0.5">
          {visibleThreads.map((thread) => {
            const isActive = activeSection === 'chat' && thread.thread_id === activeThreadId;
            const isEditing = editingId === thread.thread_id;

            return (
              <li
                key={thread.thread_id}
                className={cn(
                  'group relative flex items-center gap-1.5 rounded-lg px-2.5 py-2 text-[13px] transition-colors',
                  isActive
                    ? 'bg-white font-medium text-slate-950 shadow-[0_1px_2px_rgba(15,23,42,0.06)] ring-1 ring-slate-200/90'
                    : 'text-slate-600 hover:bg-slate-200/55 hover:text-slate-950',
                )}
              >
                {isEditing ? (
                  <div className="flex flex-1 items-center gap-1">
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
                      className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
                    >
                      <MessageSquare
                        className={cn(
                          'size-3.5 shrink-0 transition-colors',
                          isActive ? 'text-slate-900' : 'text-slate-400 group-hover:text-slate-600',
                        )}
                      />
                      <span className="truncate">{thread.title}</span>
                    </button>
                    <div
                      className={cn(
                        'hidden items-center gap-0.5 pl-1 group-hover:flex',
                        isActive ? 'bg-white' : 'bg-slate-200/55',
                      )}
                    >
                      <button
                        type="button"
                        title="重命名"
                        onClick={() => startEdit(thread)}
                        className="cursor-pointer rounded-md p-1 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-800"
                      >
                        <Pencil className="h-3 w-3" />
                      </button>
                      <button
                        type="button"
                        title="删除"
                        onClick={() => setPendingDeleteThread(thread)}
                        className="cursor-pointer rounded-md p-1 text-slate-400 transition-colors hover:bg-rose-50 hover:text-rose-600"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  </>
                )}
              </li>
            );
          })}
        </ul>
      </div>

      <div className="border-t border-slate-200/80 p-3">
        <AccountMenu username={username} onSettings={onOpenSettings} onLogout={onLogout} />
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
              ? `删除后将永久清空会话「${pendingDeleteThread.title}」及其历史记忆，此操作不可撤销。`
              : undefined
          }
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteThread(null)}>
              取消
            </Button>
            <Button
              size="sm"
              className="bg-red-600 text-white hover:bg-red-700"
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
