import { useState } from 'react';
import { Inbox, Pencil, Plus, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import type { AnnouncementItem, AnnouncementLevel } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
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

  function openCreate() {
    setTitle('');
    setContent('');
    setLevel('info');
    setPublished(true);
    setEditor({ kind: 'create' });
  }

  function openEdit(item: AnnouncementItem) {
    setTitle(item.title);
    setContent(item.content);
    setLevel(item.level);
    setPublished(item.published);
    setEditor({ kind: 'edit', item });
  }

  function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmedTitle = title.trim();
    const trimmedContent = content.trim();
    if (!trimmedTitle || !trimmedContent) return;

    if (editor?.kind === 'create') {
      createMutation.mutate(
        { title: trimmedTitle, content: trimmedContent, level, published },
        {
          onSuccess: () => {
            setEditor(null);
            toast.success('已新建公告');
          },
          onError: (err) => toast.error(err instanceof ApiError ? err.message : '新建公告失败'),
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
            toast.success('已保存公告');
          },
          onError: (err) => toast.error(err instanceof ApiError ? err.message : '保存公告失败'),
        },
      );
    }
  }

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

  const items = listQuery.data ?? [];

  return (
    <>
      <div className="flex min-h-[480px] min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[#E2E8F0] bg-white px-4 py-3">
          <span className="text-xs text-[#64748B]">已发布的公告将在所有用户工作台顶部展示</span>
          <Button size="sm" onClick={openCreate}>
            <Plus aria-hidden="true" className="size-3.5" />
            新建公告
          </Button>
        </div>

        <div className="relative min-h-[320px] flex-1 overflow-auto">
          <table className="w-full min-w-[640px] border-collapse text-center">
            <colgroup>
              <col className="w-[34%]" />
              <col className="w-[14%]" />
              <col className="w-[14%]" />
              <col className="w-[20%]" />
              <col className="w-[18%]" />
            </colgroup>
            <thead className="sticky top-0 z-10 bg-[#F8FAFC] shadow-[inset_0_-1px_0_#E2E8F0]">
              <tr>
                {['标题', '级别', '发布状态', '更新时间', '操作'].map((col) => (
                  <th
                    key={col}
                    scope="col"
                    className="relative h-11 px-4 text-center text-xs font-semibold whitespace-nowrap text-[#475569] select-none not-last:after:absolute not-last:after:top-1/2 not-last:after:right-0 not-last:after:h-3.5 not-last:after:w-px not-last:after:-translate-y-1/2 not-last:after:bg-[#CBD5E1] not-last:after:content-['']"
                  >
                    {col}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {items.length > 0 ? (
                items.map((item) => {
                  const badge = LEVEL_STYLE[item.level];
                  return (
                    <tr key={item.id} className="border-b border-[#F1F5F9] bg-white transition-colors hover:bg-[#F8FAFC]">
                      <td className="px-4 py-3 text-center align-middle">
                        <div className="truncate text-[13px] font-medium text-[#0F172A]" title={item.title}>
                          {item.title}
                        </div>
                      </td>
                      <td className="px-4 py-3 text-center align-middle">
                        <span className={cn('inline-flex rounded-full px-2.5 py-0.5 text-[11px] font-medium', badge.className)}>
                          {badge.label}
                        </span>
                      </td>
                      <td className="px-4 py-3 text-center align-middle">
                        <div className="inline-flex items-center justify-center gap-2">
                          <Switch
                            checked={item.published}
                            disabled={toggleMutation.isPending && toggleMutation.variables?.id === item.id}
                            aria-label={`切换公告 ${item.title} 发布状态`}
                            onCheckedChange={(checked) =>
                              toggleMutation.mutate(
                                { id: item.id, published: checked },
                                {
                                  onSuccess: () => toast.success(checked ? '公告已上线' : '公告已下线'),
                                  onError: (err) => toast.error(err instanceof ApiError ? err.message : '操作失败'),
                                },
                              )
                            }
                          />
                        </div>
                      </td>
                      <td className="px-4 py-3 text-center align-middle text-xs text-[#64748B]">
                        {formatDate(item.updated_at)}
                      </td>
                      <td className="px-4 py-3 text-center align-middle">
                        <div className="flex items-center justify-center gap-1.5">
                          <Button variant="ghost" size="icon" className="size-8" aria-label={`编辑 ${item.title}`} onClick={() => openEdit(item)}>
                            <Pencil aria-hidden="true" className="size-3.5" />
                          </Button>
                          <Button
                            variant="ghost"
                            size="icon"
                            className="size-8 hover:text-[#DC2626]"
                            aria-label={`删除 ${item.title}`}
                            onClick={() => setEditor({ kind: 'delete', item })}
                          >
                            <Trash2 aria-hidden="true" className="size-3.5" />
                          </Button>
                        </div>
                      </td>
                    </tr>
                  );
                })
              ) : (
                <tr>
                  <td colSpan={5} className="py-24 text-center align-middle">
                    <div className="flex flex-col items-center justify-center gap-2 text-[#94A3B8]">
                      <Inbox aria-hidden="true" className="size-8 stroke-[1.5]" />
                      <span className="text-xs font-medium">暂无公告</span>
                    </div>
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>

        <div className="flex shrink-0 items-center justify-between border-t border-[#E2E8F0] bg-white px-4 py-2.5 text-xs text-[#64748B]">
          <span>共 {items.length} 条</span>
        </div>
      </div>

      <DialogRoot
        open={editor !== null}
        onOpenChange={(open) => {
          if (!open && !busy) setEditor(null);
        }}
      >
        {(editor?.kind === 'create' || editor?.kind === 'edit') && (
          <DialogContent
            title={editor.kind === 'create' ? '新建公告' : '编辑公告'}
            className="w-[calc(100vw-2rem)] max-w-lg"
          >
            <form className="grid gap-4" onSubmit={handleSubmit}>
              <label className="grid gap-1.5 text-xs font-medium text-[#0F172A]">
                <span>标题</span>
                <Input
                  required
                  maxLength={120}
                  value={title}
                  placeholder="例如：系统例行维护通知"
                  onChange={(e) => setTitle(e.target.value)}
                />
              </label>

              <div className="grid grid-cols-2 gap-3">
                <div className="grid gap-1.5 text-xs font-medium text-[#0F172A]">
                  <span>级别</span>
                  <Select
                    ariaLabel="公告级别"
                    value={level}
                    options={LEVEL_OPTIONS}
                    onValueChange={(v) => setLevel(v as AnnouncementLevel)}
                  />
                </div>
                <div className="flex items-end justify-between rounded-xl border border-[#E2E8F0] px-3 py-2">
                  <span className="text-xs font-medium text-[#0F172A]">立即发布</span>
                  <Switch checked={published} aria-label="立即发布" onCheckedChange={setPublished} />
                </div>
              </div>

              <label className="grid gap-1.5 text-xs font-medium text-[#0F172A]">
                <span>正文内容</span>
                <textarea
                  required
                  rows={4}
                  maxLength={4000}
                  value={content}
                  placeholder="填写需要展示给所有用户的公告说明"
                  onChange={(e) => setContent(e.target.value)}
                  className="w-full rounded-xl border border-slate-200/90 bg-white px-3 py-2 text-xs text-slate-900 outline-none transition-all focus:border-blue-500 focus:ring-3 focus:ring-blue-500/12"
                />
              </label>

              <div className="flex justify-end gap-2">
                <Button type="button" variant="outline" disabled={busy} onClick={() => setEditor(null)}>
                  取消
                </Button>
                <Button type="submit" disabled={busy || !title.trim() || !content.trim()}>
                  {busy ? '保存中…' : '保存'}
                </Button>
              </div>
            </form>
          </DialogContent>
        )}

        {editor?.kind === 'delete' && (
          <DialogContent title="删除公告" description={`确认删除公告「${editor.item.title}」？`}>
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={busy} onClick={() => setEditor(null)}>
                取消
              </Button>
              <Button
                variant="danger"
                disabled={busy}
                onClick={() =>
                  deleteMutation.mutate(
                    { id: editor.item.id },
                    {
                      onSuccess: () => {
                        setEditor(null);
                        toast.success('已删除公告');
                      },
                      onError: (err) => toast.error(err instanceof ApiError ? err.message : '删除公告失败'),
                    },
                  )
                }
              >
                {busy ? '删除中…' : '删除'}
              </Button>
            </div>
          </DialogContent>
        )}
      </DialogRoot>
    </>
  );
}
