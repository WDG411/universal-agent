// 负责会话导航、已固定/非固定分组、批量操作管理、搜索与删除确认，兼容桌面侧栏与移动端抽屉。

import { useMemo, useState } from 'react';
import {
  Check,
  Library,
  ListChecks,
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
  knowledgeEnabled?: boolean;
  threads: ChatThreadItem[];
  activeThreadId?: string;
  isLoading: boolean;
  onSelectSection: (section: WorkspaceSection) => void;
  onSelectThread: (threadId: string) => void;
  onCreateThread: () => void;
  onRenameThread: (threadId: string, title: string) => void;
  onPinThread: (threadId: string, pinned: boolean) => void;
  onDeleteThread: (threadId: string) => void;
  onOpenSettings: () => void;
  className?: string;
}

export function ThreadSidebar({
  username,
  activeSection,
  knowledgeEnabled = true,
  threads = [],
  activeThreadId,
  isLoading,
  onSelectSection,
  onSelectThread,
  onCreateThread,
  onRenameThread,
  onPinThread,
  onDeleteThread,
  onOpenSettings,
  className,
}: ThreadSidebarProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState('');
  const [pendingDeleteThread, setPendingDeleteThread] = useState<ChatThreadItem | null>(null);
  const [searchQuery, setSearchQuery] = useState('');
  const [batchMode, setBatchMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [confirmBatchDelete, setConfirmBatchDelete] = useState(false);

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const visibleThreads = useMemo(
    () => (normalizedQuery ? threads.filter((t) => t.title.toLowerCase().includes(normalizedQuery)) : threads),
    [normalizedQuery, threads],
  );
  const { pinnedThreads, unpinnedThreads } = useMemo(() => {
    const pinned: ChatThreadItem[] = [];
    const unpinned: ChatThreadItem[] = [];
    for (const thread of visibleThreads) {
      if (thread.is_pinned) pinned.push(thread);
      else unpinned.push(thread);
    }
    return { pinnedThreads: pinned, unpinnedThreads: unpinned };
  }, [visibleThreads]);

  const validSelectedIds = useMemo(() => {
    const existing = new Set(threads.map((t) => t.thread_id));
    return new Set(Array.from(selectedIds).filter((id) => existing.has(id)));
  }, [selectedIds, threads]);

  const allVisibleSelected =
    visibleThreads.length > 0 && visibleThreads.every((thread) => validSelectedIds.has(thread.thread_id));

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

  function toggleBatchMode() {
    setBatchMode((prev) => {
      if (prev) setSelectedIds(new Set());
      return !prev;
    });
  }

  function toggleSelectThread(threadId: string) {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(threadId)) next.delete(threadId);
      else next.add(threadId);
      return next;
    });
  }

  function toggleSelectAllVisible() {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (allVisibleSelected) {
        for (const t of visibleThreads) next.delete(t.thread_id);
      } else {
        for (const t of visibleThreads) next.add(t.thread_id);
      }
      return next;
    });
  }

  function handleConfirmBatchDelete() {
    const ids = Array.from(validSelectedIds);
    setConfirmBatchDelete(false);
    setBatchMode(false);
    setSelectedIds(new Set());
    for (const id of ids) {
      onDeleteThread(id);
    }
  }

  function renderThreadRow(thread: ChatThreadItem) {
    const isActive = activeSection === 'chat' && thread.thread_id === activeThreadId;
    const isEditing = editingId === thread.thread_id;
    const isPinned = Boolean(thread.is_pinned);
    const isSelected = validSelectedIds.has(thread.thread_id);

    return (
      <li
        key={thread.thread_id}
        className={cn(
          'group flex items-center rounded-xl transition-colors duration-150',
          batchMode && isSelected
            ? 'bg-primary/14 text-on-surface'
            : isActive
              ? 'bg-surface-container-highest/80 text-on-surface shadow-subtle dark:bg-surface-container-high'
              : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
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
              className="h-7 rounded-lg px-2 text-xs"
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
              onClick={() => {
                if (batchMode) {
                  toggleSelectThread(thread.thread_id);
                } else {
                  onSelectThread(thread.thread_id);
                }
              }}
              className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 px-3 py-2 text-left focus:outline-none"
            >
              {batchMode ? (
                <span
                  aria-hidden="true"
                  className={cn(
                    'flex size-4 shrink-0 items-center justify-center rounded border transition-colors',
                    isSelected
                      ? 'border-primary bg-primary text-on-primary'
                      : 'border-outline bg-surface-container-lowest dark:bg-surface-container',
                  )}
                >
                  {isSelected && <Check className="size-3 stroke-[2.5]" />}
                </span>
              ) : isPinned ? (
                <Pin className="size-3.5 shrink-0 text-primary" aria-label="已固定" />
              ) : (
                <MessageSquare
                  className={cn(
                    'size-3.5 shrink-0',
                    isActive ? 'text-primary' : 'text-on-surface-variant/75',
                  )}
                />
              )}
              <span
                className={cn(
                  'truncate text-[13px]',
                  isActive ? 'font-semibold text-on-surface' : 'font-normal',
                )}
              >
                {thread.title}
              </span>
            </button>
            {!batchMode && (
              <div className="flex shrink-0 items-center gap-0.5 pr-1.5 opacity-100 transition-opacity duration-150 md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100">
                <button
                  type="button"
                  title={isPinned ? '取消固定' : '固定'}
                  aria-label={isPinned ? `取消固定 ${thread.title}` : `固定 ${thread.title}`}
                  onClick={() => onPinThread(thread.thread_id, !isPinned)}
                  className={cn(
                    'inline-flex size-6 cursor-pointer items-center justify-center rounded-md hover:bg-surface-container-lowest dark:hover:bg-surface-container-highest',
                    isPinned ? 'text-primary' : 'text-on-surface-variant hover:text-primary',
                  )}
                >
                  {isPinned ? <PinOff className="size-3" /> : <Pin className="size-3" />}
                </button>
                <button
                  type="button"
                  title="重命名"
                  aria-label={`重命名 ${thread.title}`}
                  onClick={() => startEdit(thread)}
                  className="inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-on-surface-variant hover:bg-surface-container-lowest hover:text-primary dark:hover:bg-surface-container-highest"
                >
                  <Pencil className="size-3" />
                </button>
                <button
                  type="button"
                  title="删除"
                  aria-label={`删除 ${thread.title}`}
                  onClick={() => setPendingDeleteThread(thread)}
                  className="inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-on-surface-variant hover:bg-surface-container-lowest hover:text-error dark:hover:bg-surface-container-highest"
                >
                  <Trash2 className="size-3" />
                </button>
              </div>
            )}
          </>
        )}
      </li>
    );
  }

  return (
    <aside
      className={cn(
        'flex h-full w-64 shrink-0 flex-col border-r border-outline-variant bg-surface-container-low text-on-surface',
        className,
      )}
    >
      {/* 品牌顶栏 */}
      <div className="flex h-14 shrink-0 items-center justify-between border-b border-outline-variant px-4">
        <div className="flex items-center gap-2.5">
          <BrandLogo size="xs" />
          <span className="font-headline text-[15px] font-semibold tracking-tight text-on-surface">
            Universal Agent
          </span>
        </div>
      </div>

      {/* 主操作：开启新对话 */}
      <div className="p-3">
        <button
          type="button"
          onClick={onCreateThread}
          className="inline-flex h-9 w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-primary px-4 text-[13px] font-medium text-on-primary shadow-subtle transition-colors duration-150 hover:bg-primary-container hover:text-on-primary-container focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30"
        >
          <Plus className="size-4" />
          <span>开启新对话</span>
        </button>
      </div>

      {/* 一级工作区滑动胶囊切换：对话 / 知识库（管理员关闭知识库入口时隐藏） */}
      {knowledgeEnabled && (
        <div className="px-3 pb-3">
          <div
            role="tablist"
            aria-label="工作区切换"
            className="relative grid grid-cols-2 gap-1 rounded-full border border-outline-variant/60 bg-surface-container p-1"
          >
            <span
              aria-hidden="true"
              className={cn(
                'pointer-events-none absolute inset-y-1 left-1 w-[calc(50%-0.25rem)] rounded-full bg-surface-container-lowest shadow-subtle transition-transform duration-200 ease-out dark:bg-surface-container-high',
                activeSection === 'knowledge' && 'translate-x-full',
              )}
            />
            <button
              role="tab"
              type="button"
              aria-selected={activeSection === 'chat'}
              onClick={() => onSelectSection('chat')}
              className={cn(
                'relative z-10 flex cursor-pointer items-center justify-center gap-1.5 rounded-full py-1.5 text-xs font-medium transition-colors duration-150',
                activeSection === 'chat' ? 'text-primary' : 'text-on-surface-variant hover:text-on-surface',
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
                'relative z-10 flex cursor-pointer items-center justify-center gap-1.5 rounded-full py-1.5 text-xs font-medium transition-colors duration-150',
                activeSection === 'knowledge' ? 'text-primary' : 'text-on-surface-variant hover:text-on-surface',
              )}
            >
              <Library className="size-3.5" />
              <span>知识库</span>
            </button>
          </div>
        </div>
      )}

      {/* 历史会话标题 + 批量操作切换按钮 */}
      <div className="flex items-center justify-between px-4 pb-2">
        <span className="text-[11px] font-medium text-on-surface-variant">
          历史会话{visibleThreads.length > 0 ? ` · ${visibleThreads.length}` : ''}
        </span>
        {threads.length > 0 && (
          <button
            id="batch-mode-toggle"
            type="button"
            onClick={toggleBatchMode}
            title={batchMode ? '退出批量操作' : '批量操作'}
            aria-label={batchMode ? '退出批量操作' : '批量操作'}
            aria-pressed={batchMode}
            className={cn(
              'inline-flex h-6 cursor-pointer items-center gap-1 rounded-full px-2 text-[11px] font-medium transition-colors',
              batchMode
                ? 'bg-primary/14 text-primary'
                : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
            )}
          >
            <ListChecks className="size-3.5" />
            <span>{batchMode ? '完成' : '批量'}</span>
          </button>
        )}
      </div>

      {threads.length > 0 && (
        <div className="px-3 pb-2">
          <label className="relative flex items-center">
            <Search className="pointer-events-none absolute left-3 size-3.5 text-on-surface-variant" />
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="搜索历史会话…"
              aria-label="筛选历史会话"
              className="h-8 w-full rounded-full border border-outline-variant/60 bg-surface-container pr-3 pl-8.5 text-xs text-on-surface placeholder:text-on-surface-variant/70 transition-colors focus:border-primary focus:bg-surface-container-lowest focus:outline-none focus:ring-2 focus:ring-primary/20 dark:focus:bg-surface-container-high"
            />
          </label>
        </div>
      )}

      {/* 批量操作条 */}
      {batchMode && visibleThreads.length > 0 && (
        <div className="mx-3 mb-2 flex items-center justify-between gap-1 rounded-xl border border-outline-variant bg-surface-container px-2.5 py-1.5 text-[11px]">
          <button
            type="button"
            onClick={toggleSelectAllVisible}
            className="cursor-pointer font-medium text-primary hover:underline"
          >
            {allVisibleSelected ? '取消全选' : '全选'}
          </button>
          <span className="font-mono tabular-nums text-on-surface-variant">
            已选 {validSelectedIds.size}
          </span>
          <button
            type="button"
            disabled={validSelectedIds.size === 0}
            onClick={() => setConfirmBatchDelete(true)}
            className="cursor-pointer font-medium text-error disabled:cursor-not-allowed disabled:opacity-40"
          >
            删除
          </button>
        </div>
      )}

      <nav aria-label="历史会话列表" className="flex-1 overflow-y-auto px-2 pb-3">
        {isLoading && (
          <div className="space-y-1.5 px-1 py-2">
            {[1, 2, 3].map((i) => (
              <div key={i} className="h-8 animate-pulse rounded-xl bg-surface-container-high/70" />
            ))}
          </div>
        )}

        {!isLoading && visibleThreads.length === 0 && (
          <div className="px-3 py-8 text-center text-xs text-on-surface-variant">
            {normalizedQuery ? '未找到匹配会话' : '暂无会话记录'}
          </div>
        )}

        {pinnedThreads.length > 0 && (
          <div className="mb-2">
            <div className="flex items-center justify-between px-3 py-1 text-[11px] font-medium text-on-surface-variant/80">
              <span>已固定</span>
              <span className="font-mono text-[10px] tabular-nums">{pinnedThreads.length}</span>
            </div>
            <ul className="flex flex-col gap-0.5">{pinnedThreads.map(renderThreadRow)}</ul>
          </div>
        )}

        {unpinnedThreads.length > 0 && (
          <div>
            {pinnedThreads.length > 0 && (
              <div className="flex items-center justify-between px-3 py-1 text-[11px] font-medium text-on-surface-variant/80">
                <span>最近对话</span>
                <span className="font-mono text-[10px] tabular-nums">{unpinnedThreads.length}</span>
              </div>
            )}
            <ul className="flex flex-col gap-0.5">{unpinnedThreads.map(renderThreadRow)}</ul>
          </div>
        )}
      </nav>

      <div className="border-t border-outline-variant p-3">
        <AccountMenu username={username} onSettings={onOpenSettings} />
      </div>

      {/* 单条删除确认弹窗 */}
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

      {/* 批量删除确认弹窗 */}
      <DialogRoot open={confirmBatchDelete} onOpenChange={setConfirmBatchDelete}>
        <DialogContent
          title="确认批量删除会话"
          description={`确认永久删除已选中的 ${validSelectedIds.size} 个历史会话吗？此操作不可撤销。`}
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="outline" size="sm" onClick={() => setConfirmBatchDelete(false)}>
              取消
            </Button>
            <Button size="sm" variant="danger" onClick={handleConfirmBatchDelete}>
              删除 {validSelectedIds.size} 项
            </Button>
          </div>
        </DialogContent>
      </DialogRoot>
    </aside>
  );
}
