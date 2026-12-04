import { useCallback, useMemo, useState } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Pencil, Plus, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import type { AnnouncementItem, AnnouncementLevel } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Select } from '@/shared/components/ui/Select';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import {
  useConsoleAnnouncements,
  useCreateAnnouncement,
  useDeleteAnnouncement,
  useToggleAnnouncement,
  useUpdateAnnouncement,
} from './api';

const LEVEL_OPTIONS = [
  { value: 'info', label: '普通通知' },
  { value: 'warning', label: '维护提醒' },
  { value: 'important', label: '重要公告' },
];

const LEVEL_STYLE: Record<AnnouncementLevel, { label: string; className: string }> = {
  info: { label: '普通通知', className: 'bg-[#DBEAFE] text-[#1D4ED8]' },
  warning: { label: '维护提醒', className: 'bg-[#FEF3C7] text-[#B45309]' },
  important: { label: '重要公告', className: 'bg-[#FEE2E2] text-[#991B1B]' },
};

function formatDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

type EditorState =
  | { kind: 'create' }
  | { kind: 'edit'; item: AnnouncementItem }
  | { kind: 'delete'; item: AnnouncementItem };

export function AnnouncementManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const canWrite = hasPermission(currentUser, PERMISSIONS.CONSOLE_ANNOUNCEMENTS_WRITE);

  const listQuery = useConsoleAnnouncements();
  const createMutation = useCreateAnnouncement();
  const updateMutation = useUpdateAnnouncement();
  const toggleMutation = useToggleAnnouncement();
  const deleteMutation = useDeleteAnnouncement();

  const [editor, setEditor] = useState<EditorState | null>(null);
  const [title, setTitle] = useState('');
  const [content, setContent] = useState('');
  const [level, setLevel] = useState<AnnouncementLevel>('info');
  const [published, setPublished] = useState(true);

  const busy = createMutation.isPending || updateMutation.isPending || deleteMutation.isPending;

  const openCreate = useCallback(() => {
    setTitle('');
    setContent('');
    setLevel('info');
    setPublished(true);
    setEditor({ kind: 'create' });
  }, []);

  const openEdit = useCallback((item: AnnouncementItem) => {
    setTitle(item.title);
    setContent(item.content);
    setLevel(item.level);
    setPublished(item.published);
    setEditor({ kind: 'edit', item });
  }, []);

  const handleToggle = useCallback(
    (item: AnnouncementItem, nextPublished: boolean) => {
      toggleMutation.mutate(
        { id: item.id, published: nextPublished },
        {
          onSuccess: (updated) => {
            toast.success(updated.published ? `已发布公告「${updated.title}」` : `已下线公告「${updated.title}」`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '切换公告状态失败');
          },
        },
      );
    },
    [toggleMutation],
  );

  const filters = useMemo<TableColumnFilter<AnnouncementItem>[]>(
    () => [
      {
        column: 'level',
        label: '级别',
        options: LEVEL_OPTIONS,
        valueOf: (row) => row.level,
      },
      {
        column: 'published',
        label: '发布状态',
        options: [
          { value: 'published', label: '已发布' },
          { value: 'draft', label: '草稿' },
        ],
        valueOf: (row) => (row.published ? 'published' : 'draft'),
      },
    ],
    [],
  );

  const columns = useMemo<ColumnDef<AnnouncementItem, unknown>[]>(() => {
    const cols: ColumnDef<AnnouncementItem, unknown>[] = [
      {
        id: 'title',
        header: '标题与内容',
        enableSorting: false,
        meta: { widthClass: 'w-[40%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <div className="mx-auto max-w-[340px] space-y-0.5 text-center">
            <div className="truncate text-[13px] font-medium text-[#0F172A]">{row.original.title}</div>
            <div className="truncate text-xs text-[#64748B]">{row.original.content}</div>
          </div>
        ),
      },
      {
        id: 'level',
        header: '级别',
        enableSorting: false,
        meta: { widthClass: 'w-[14%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const style = LEVEL_STYLE[row.original.level];
          return (
            <span className={cn('inline-flex items-center rounded-full px-2 py-0.5 text-[11px] font-medium whitespace-nowrap', style.className)}>
              {style.label}
            </span>
          );
        },
      },
      {
        id: 'published',
        header: '发布状态',
        enableSorting: false,
        meta: { widthClass: 'w-[16%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          const toggling = toggleMutation.isPending && toggleMutation.variables?.id === item.id;
          return canWrite ? (
            <div className="inline-flex items-center justify-center gap-2">
              <Switch
                checked={item.published}
                disabled={toggling}
                aria-label={`切换公告 ${item.title} 发布状态`}
                onCheckedChange={(checked) => handleToggle(item, checked)}
              />
              <span className={cn('text-xs font-medium', item.published ? 'text-[#0F766E]' : 'text-[#64748B]')}>
                {item.published ? '已发布' : '草稿'}
              </span>
            </div>
          ) : (
            <span className={cn('inline-flex items-center justify-center gap-1.5 text-xs font-medium', item.published ? 'text-[#0F766E]' : 'text-[#64748B]')}>
              <span aria-hidden="true" className={cn('size-1.5 rounded-full', item.published ? 'bg-[#059669]' : 'bg-slate-400')} />
              {item.published ? '已发布' : '草稿'}
            </span>
          );
        },
      },
      {
        id: 'updated_at',
        header: '更新时间',
        accessorKey: 'updated_at',
        enableSorting: true,
        meta: { widthClass: 'w-[18%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => (
          <span className="font-mono text-xs whitespace-nowrap text-[#64748B]">
            {formatDate(row.original.updated_at)}
          </span>
        ),
      },
    ];

    if (canWrite) {
      cols.push({
        id: 'actions',
        header: '操作',
        enableSorting: false,
        meta: { widthClass: 'w-[12%]' } satisfies DataTableColumnMeta,
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="flex items-center justify-center gap-1">
              <Button
                variant="ghost"
                size="icon"
                className="size-8"
                aria-label={`编辑公告 ${item.title}`}
                title="编辑公告"
                onClick={() => openEdit(item)}
              >
                <Pencil aria-hidden="true" className="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-8 hover:text-[#DC2626]"
                aria-label={`删除公告 ${item.title}`}
                title="删除公告"
                onClick={() => setEditor({ kind: 'delete', item })}
              >
                <Trash2 aria-hidden="true" className="size-3.5" />
              </Button>
            </div>
          );
        },
      });
    }

    return cols;
  }, [canWrite, handleToggle, openEdit, toggleMutation.isPending, toggleMutation.variables?.id]);

  function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmedTitle = title.trim();
    const trimmedContent = content.trim();
    if (!trimmedTitle || !trimmedContent) {
      toast.error('请填写公告标题与正文内容');
      return;
    }

    if (editor?.kind === 'create') {
      createMutation.mutate(
        { title: trimmedTitle, content: trimmedContent, level, published },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success(published ? '已新建并发布公告' : '已保存公告草稿');
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '新建公告失败');
          },
        },
      );
      return;
    }

    if (editor?.kind === 'edit') {
      updateMutation.mutate(
        { id: editor.item.id, title: trimmedTitle, content: trimmedContent, level, published },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success('公告已更新');
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '更新公告失败');
          },
        },
      );
    }
  }

  function handleDelete() {
    if (editor?.kind !== 'delete') return;
    deleteMutation.mutate(
      { id: editor.item.id },
      {
        onSuccess: () => {
          setEditor(null);
          toast.success('公告已删除');
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '删除公告失败');
        },
      },
    );
  }

  const getRowId = useCallback((row: AnnouncementItem) => row.id, []);
  const searchText = useCallback((row: AnnouncementItem) => `${row.title} ${row.content}`, []);

  if (listQuery.isPending) {
    return (
      <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
        正在加载公告列表…
      </div>
    );
  }

  if (listQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{listQuery.error instanceof ApiError ? listQuery.error.message : '加载公告列表失败'}</span>
        <Button size="sm" variant="outline" onClick={() => void listQuery.refetch()}>重试</Button>
      </div>
    );
  }

  return (
    <>
      <DataTable
        label="公告"
        data={listQuery.data ?? []}
        columns={columns}
        getRowId={getRowId}
        filters={filters}
        searchText={searchText}
        searchPlaceholder="搜索公告标题或内容"
        action={
          canWrite ? (
            <Button size="sm" onClick={openCreate}>
              <Plus aria-hidden="true" className="size-3.5" />
              新建公告
            </Button>
          ) : undefined
        }
      />

      <DialogRoot open={Boolean(editor)} onOpenChange={(open) => !open && !busy && setEditor(null)}>
        {editor?.kind === 'delete' ? (
          <DialogContent
            title={`删除公告「${editor.item.title}」？`}
            description="删除后无法恢复，若公告正在工作台展示也会立即消失。"
            className="max-w-md"
          >
            <div className="flex justify-end gap-2 pt-2">
              <Button variant="ghost" disabled={busy} onClick={() => setEditor(null)}>
                取消
              </Button>
              <Button variant="danger" disabled={busy} onClick={handleDelete}>
                {busy ? '删除中…' : '确认删除'}
              </Button>
            </div>
          </DialogContent>
        ) : editor ? (
          <DialogContent
            title={editor.kind === 'create' ? '新建系统公告' : '编辑系统公告'}
            description="发布后将展示在所有已登录用户的工作台顶部。"
            className="max-w-lg"
          >
            <form className="space-y-4" onSubmit={handleSubmit}>
              <div className="space-y-1.5">
                <label htmlFor="announcement-title" className="text-xs font-medium text-[#334155]">
                  公告标题
                </label>
                <Input
                  id="announcement-title"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  placeholder="例如：系统例行维护通知"
                  maxLength={120}
                  required
                />
              </div>

              <div className="space-y-1.5">
                <label htmlFor="announcement-content" className="text-xs font-medium text-[#334155]">
                  公告内容
                </label>
                <textarea
                  id="announcement-content"
                  value={content}
                  onChange={(e) => setContent(e.target.value)}
                  placeholder="请输入展示给用户的完整说明…"
                  rows={4}
                  maxLength={4000}
                  required
                  className="w-full rounded-lg border border-[#E2E8F0] bg-white px-3 py-2 text-sm text-[#0F172A] placeholder:text-[#94A3B8] focus:border-[#1D4ED8] focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-4">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-medium text-[#334155]">提醒级别</span>
                  <Select
                    ariaLabel="提醒级别"
                    value={level}
                    onValueChange={(value) => setLevel(value as AnnouncementLevel)}
                    options={LEVEL_OPTIONS}
                    className="h-9 w-36 rounded-lg text-xs"
                  />
                </div>

                <label className="flex items-center gap-2 text-xs font-medium text-[#334155]">
                  <span>立即发布</span>
                  <Switch checked={published} onCheckedChange={setPublished} aria-label="立即发布" />
                </label>
              </div>

              <div className="flex justify-end gap-2 pt-2">
                <Button type="button" variant="ghost" disabled={busy} onClick={() => setEditor(null)}>
                  取消
                </Button>
                <Button type="submit" disabled={busy}>
                  {busy ? '保存中…' : '保存'}
                </Button>
              </div>
            </form>
          </DialogContent>
        ) : null}
      </DialogRoot>
    </>
  );
}
