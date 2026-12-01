// 负责会话导航、标题草稿和删除确认。持久化由外层回调完成。

import { useState } from 'react';
import {
  BookOpen,
  Check,
  LogOut,
  MessageSquare,
  Pencil,
  Sparkles,
  SquarePen,
  Trash2,
  X,
} from 'lucide-react';
import type { ChatThreadItem } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';

export type WorkspaceSection = 'chat' | 'knowledge';

interface ThreadSidebarProps {
  username: string;
  activeSection: WorkspaceSection;
  knowledgeCount: number;
  threads: ChatThreadItem[];
  activeThreadId?: string;
  isLoading: boolean;
  onSelectSection: (section: WorkspaceSection) => void;
  onSelectThread: (threadId: string) => void;
  onCreateThread: () => void;
  onRenameThread: (threadId: string, title: string) => void;
  onDeleteThread: (threadId: string) => void;
  onLogout: () => void;
}

export function ThreadSidebar({
  username,
  activeSection,
  knowledgeCount = 0,
  threads = [],
  activeThreadId,
  isLoading,
  onSelectSection,
  onSelectThread,
  onCreateThread,
  onRenameThread,
  onDeleteThread,
  onLogout,
}: ThreadSidebarProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState('');
  const [pendingDeleteThread, setPendingDeleteThread] = useState<ChatThreadItem | null>(null);

  // 改名前把当前标题置入本地草稿，避免编辑中改变服务端缓存。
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

  const avatarLetter = username.slice(0, 1).toUpperCase();

  return (
    <aside className="flex h-full w-[264px] shrink-0 flex-col border-r border-zinc-200/80 bg-[#f4f4f5]">
      <div className="flex h-13 items-center justify-between px-3.5">
        <div className="flex items-center gap-2">
          <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-zinc-900 text-white shadow-2xs">
            <Sparkles className="h-3.5 w-3.5" />
          </div>
          <span className="text-sm font-semibold tracking-tight text-zinc-900">Learn Agent</span>
        </div>

        <Button
          size="icon"
          variant="ghost"
          onClick={onCreateThread}
          title="新建会话"
          className="h-8 w-8 rounded-lg text-zinc-600 hover:bg-zinc-200/70 hover:text-zinc-950"
        >
          <SquarePen className="h-4 w-4" />
        </Button>
      </div>

      {/* 一级工作区导航切换：对话 / 知识库 */}
      <div className="px-3 pb-2.5">
        <div className="grid grid-cols-2 rounded-xl bg-zinc-200/70 p-0.5 text-xs font-medium">
          <button
            type="button"
            onClick={() => onSelectSection('chat')}
            className={cn(
              'flex items-center justify-center gap-1.5 rounded-[10px] py-1.5 transition-all cursor-pointer',
              activeSection === 'chat'
                ? 'bg-white text-zinc-950 shadow-2xs'
                : 'text-zinc-600 hover:text-zinc-900',
            )}
          >
            <MessageSquare className="h-3.5 w-3.5" />
            <span>对话</span>
          </button>
          <button
            type="button"
            onClick={() => onSelectSection('knowledge')}
            className={cn(
              'flex items-center justify-center gap-1.5 rounded-[10px] py-1.5 transition-all cursor-pointer',
              activeSection === 'knowledge'
                ? 'bg-white text-zinc-950 shadow-2xs'
                : 'text-zinc-600 hover:text-zinc-900',
            )}
          >
            <BookOpen className="h-3.5 w-3.5" />
            <span>知识库</span>
            {knowledgeCount > 0 && (
              <span className="rounded-full bg-zinc-200/80 px-1.5 text-[10px] text-zinc-700">
                {knowledgeCount}
              </span>
            )}
          </button>
        </div>
      </div>

      <div className="px-3 pb-2">
        <button
          type="button"
          onClick={onCreateThread}
          className="flex h-9 w-full items-center gap-2 rounded-xl border border-zinc-200/90 bg-white px-3 text-xs font-medium text-zinc-700 shadow-2xs transition-all hover:border-zinc-300 hover:text-zinc-950 cursor-pointer"
        >
          <SquarePen className="h-3.5 w-3.5 text-zinc-500" />
          <span>开启新对话</span>
        </button>
      </div>

      <div className="px-4 pt-2 pb-1.5 text-[11px] font-medium tracking-wide text-zinc-400">
        历史会话
      </div>

      <div className="flex-1 overflow-y-auto px-2.5 pb-3">
        {isLoading && (
          <div className="space-y-1.5 px-1 py-2">
            {[1, 2, 3].map((i) => (
              <div key={i} className="h-8 animate-pulse rounded-lg bg-zinc-200/60" />
            ))}
          </div>
        )}

        {!isLoading && threads.length === 0 && (
          <div className="px-3 py-8 text-center text-xs text-zinc-400">暂无会话记录</div>
        )}

        <ul className="space-y-0.5">
          {threads.map((thread) => {
            const isActive = activeSection === 'chat' && thread.thread_id === activeThreadId;
            const isEditing = editingId === thread.thread_id;

            return (
              <li
                key={thread.thread_id}
                className={cn(
                  'group relative flex items-center gap-1.5 rounded-xl px-2.5 py-2 text-[13px] transition-all',
                  isActive
                    ? 'bg-white font-medium text-zinc-950 shadow-[0_1px_2px_rgba(0,0,0,0.04)] ring-1 ring-zinc-200/80'
                    : 'text-zinc-600 hover:bg-zinc-200/55 hover:text-zinc-900',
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
                      className="flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer"
                    >
                      <MessageSquare
                        className={cn(
                          'h-3.5 w-3.5 shrink-0 transition-colors',
                          isActive ? 'text-zinc-800' : 'text-zinc-400',
                        )}
                      />
                      <span className="truncate">{thread.title}</span>
                    </button>
                    <div
                      className={cn(
                        'hidden items-center gap-0.5 pl-1 group-hover:flex',
                        isActive ? 'bg-white' : 'bg-zinc-200/55',
                      )}
                    >
                      <button
                        type="button"
                        title="重命名"
                        onClick={() => startEdit(thread)}
                        className="rounded-md p-1 text-zinc-400 transition-colors hover:bg-zinc-100 hover:text-zinc-800 cursor-pointer"
                      >
                        <Pencil className="h-3 w-3" />
                      </button>
                      <button
                        type="button"
                        title="删除"
                        onClick={() => setPendingDeleteThread(thread)}
                        className="rounded-md p-1 text-zinc-400 transition-colors hover:bg-red-50 hover:text-red-600 cursor-pointer"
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

      <div className="border-t border-zinc-200/80 p-3">
        <div className="flex items-center justify-between rounded-xl px-2 py-1.5 transition-colors hover:bg-zinc-200/50">
          <div className="flex min-w-0 items-center gap-2.5">
            <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-zinc-900 text-xs font-semibold text-white">
              {avatarLetter}
            </div>
            <div className="min-w-0">
              <div className="truncate text-xs font-medium text-zinc-900">{username}</div>
              <div className="flex items-center gap-1 text-[10px] text-zinc-400">
                <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
                <span>已登录</span>
              </div>
            </div>
          </div>
          <Button
            size="icon"
            variant="ghost"
            title="退出登录"
            onClick={onLogout}
            className="h-7 w-7 text-zinc-500 hover:bg-zinc-200/80 hover:text-zinc-900"
          >
            <LogOut className="h-3.5 w-3.5" />
          </Button>
        </div>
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
