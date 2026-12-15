// 知识库侧边栏：展示知识库集合卡片，并托管新建、重命名与删除知识库弹窗。

import { useState } from 'react';
import { BookOpen, FolderPlus, Pencil, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import type { KnowledgeBaseItem } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot, DialogTrigger } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import {
  useCreateKnowledgeBase,
  useDeleteKnowledgeBase,
  useUpdateKnowledgeBase,
} from '../api';

interface KnowledgeBaseSidebarProps {
  knowledgeBases: KnowledgeBaseItem[];
  activeKbId?: string;
  isLoading: boolean;
  onSelectKb: (kbId: string) => void;
  onKnowledgeBaseDeleted: (kbId: string) => void;
}

export function KnowledgeBaseSidebar({
  knowledgeBases,
  activeKbId,
  isLoading,
  onSelectKb,
  onKnowledgeBaseDeleted,
}: KnowledgeBaseSidebarProps) {
  const createKbMutation = useCreateKnowledgeBase();
  const updateKbMutation = useUpdateKnowledgeBase();
  const deleteKbMutation = useDeleteKnowledgeBase();

  const [createOpen, setCreateOpen] = useState(false);
  const [newName, setNewName] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [editingKb, setEditingKb] = useState<KnowledgeBaseItem | null>(null);
  const [editName, setEditName] = useState('');
  const [editDesc, setEditDesc] = useState('');
  const [pendingDeleteKb, setPendingDeleteKb] = useState<KnowledgeBaseItem | null>(null);

  async function handleCreateKb() {
    if (!newName.trim()) return;
    try {
      const created = await createKbMutation.mutateAsync({
        name: newName.trim(),
        description: newDesc.trim(),
      });
      onSelectKb(created.kb_id);
      setNewName('');
      setNewDesc('');
      setCreateOpen(false);
      toast.success(`知识库「${created.name}」已创建`);
    } catch (err) {
      toast.error(getErrorMessage(err, '创建知识库失败'));
    }
  }

  function openEditKb(kb: KnowledgeBaseItem) {
    setEditingKb(kb);
    setEditName(kb.name);
    setEditDesc(kb.description || '');
  }

  async function handleUpdateKb() {
    if (!editingKb || !editName.trim()) return;
    try {
      const updated = await updateKbMutation.mutateAsync({
        kb_id: editingKb.kb_id,
        name: editName.trim(),
        description: editDesc.trim(),
      });
      setEditingKb(null);
      toast.success(`知识库已更新为「${updated.name}」`);
    } catch (err) {
      toast.error(getErrorMessage(err, '更新知识库失败'));
    }
  }

  async function handleDeleteKb(kb: KnowledgeBaseItem) {
    try {
      await deleteKbMutation.mutateAsync({ kb_id: kb.kb_id });
      onKnowledgeBaseDeleted(kb.kb_id);
      toast.info(`已删除知识库「${kb.name}」`);
    } catch (err) {
      toast.error(getErrorMessage(err, '删除知识库失败'));
    }
  }

  return (
    <>
      <div className="flex max-h-52 w-full shrink-0 flex-col border-b border-outline-variant bg-surface-container-lowest md:h-full md:max-h-none md:w-72 md:border-r md:border-b-0 dark:bg-surface-container-low">
        <div className="flex h-12 shrink-0 items-center justify-between border-b border-outline-variant px-3.5 md:h-14 md:px-4">
          <div className="flex items-center gap-2">
            <BookOpen className="h-4 w-4 text-primary" />
            <h2 className="font-headline text-sm font-semibold tracking-tight text-on-surface">知识库集合</h2>
          </div>

          <DialogRoot open={createOpen} onOpenChange={setCreateOpen}>
            <DialogTrigger asChild>
              <Button size="sm" className="h-7 px-2.5 text-xs">
                <FolderPlus className="h-3.5 w-3.5" />
                新建
              </Button>
            </DialogTrigger>
            <DialogContent
              title="新建知识库"
              description="创建独立的领域文档空间，支持父子分块持久化（PostgreSQL + Milvus 3.0）"
            >
              <div className="space-y-4">
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-on-surface">
                    知识库名称
                  </label>
                  <Input
                    value={newName}
                    onChange={(e) => setNewName(e.target.value)}
                    placeholder="例如：后端开发规范手册"
                    autoFocus
                  />
                </div>
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-on-surface">
                    用途说明（可选）
                  </label>
                  <Input
                    value={newDesc}
                    onChange={(e) => setNewDesc(e.target.value)}
                    placeholder="简述包含的文档范围，辅助知识库助手检索"
                  />
                </div>
                <div className="flex justify-end gap-2 pt-2">
                  <Button variant="outline" size="sm" onClick={() => setCreateOpen(false)}>
                    取消
                  </Button>
                  <Button
                    size="sm"
                    disabled={!newName.trim() || createKbMutation.isPending}
                    onClick={() => void handleCreateKb()}
                  >
                    {createKbMutation.isPending ? '创建中...' : '创建知识库'}
                  </Button>
                </div>
              </div>
            </DialogContent>
          </DialogRoot>
        </div>

        <div className="flex-1 space-y-2 overflow-y-auto p-2.5 md:p-3">
          {isLoading && (
            <div className="space-y-2 p-1">
              {[1, 2].map((i) => (
                <div key={i} className="h-16 animate-pulse rounded-xl bg-surface-container-high/70 md:h-20" />
              ))}
            </div>
          )}

          {!isLoading && knowledgeBases.length === 0 && (
            <div className="px-3 py-6 text-center text-xs text-on-surface-variant md:py-10">
              暂无知识库，点击右上角「新建」
            </div>
          )}

          {knowledgeBases.map((kb) => {
            const selected = activeKbId === kb.kb_id;
            const docs = Array.isArray(kb.documents) ? kb.documents : [];
            const parentChunks = docs.reduce((acc, d) => acc + d.parent_chunks, 0);
            const childChunks = docs.reduce((acc, d) => acc + d.child_chunks, 0);
            return (
              <div
                key={kb.kb_id}
                onClick={() => onSelectKb(kb.kb_id)}
                className={cn(
                  'group relative cursor-pointer rounded-xl border p-2.5 transition-all md:p-3',
                  selected
                    ? 'border-primary/50 bg-primary/8 shadow-subtle ring-1 ring-primary/15'
                    : 'border-outline-variant bg-surface-container-low/60 hover:border-outline hover:bg-surface-container dark:bg-surface-container',
                )}
              >
                <div className="flex items-start justify-between gap-2">
                  <span className="truncate text-xs font-semibold text-on-surface">{kb.name}</span>
                  <div className="flex shrink-0 items-center gap-0.5 opacity-100 transition-opacity md:opacity-0 md:group-hover:opacity-100">
                    <button
                      type="button"
                      title="重命名知识库"
                      aria-label="重命名知识库"
                      onClick={(e) => {
                        e.stopPropagation();
                        openEditKb(kb);
                      }}
                      className="cursor-pointer rounded-md p-1 text-on-surface-variant transition-colors hover:bg-primary/12 hover:text-primary"
                    >
                      <Pencil className="h-3 w-3" />
                    </button>
                    <button
                      type="button"
                      title="删除知识库"
                      aria-label="删除知识库"
                      onClick={(e) => {
                        e.stopPropagation();
                        setPendingDeleteKb(kb);
                      }}
                      className="cursor-pointer rounded-md p-1 text-on-surface-variant transition-colors hover:bg-error-container hover:text-error"
                    >
                      <Trash2 className="h-3 w-3" />
                    </button>
                  </div>
                </div>
                <p className="mt-1 line-clamp-2 text-[11px] leading-relaxed text-on-surface-variant">
                  {kb.description || '未填写描述'}
                </p>
                <div className="mt-2 flex items-center gap-2 text-[10px] text-on-surface-variant md:mt-2.5">
                  <span className="tabular-nums">{docs.length} 篇文档</span>
                  <span>·</span>
                  <span>{kb.config.hybrid_bm25 ? 'Dense + BM25' : 'Dense'}</span>
                </div>
                <div className="mt-2 hidden items-center gap-3 border-t border-outline-variant/60 pt-2 text-[10px] text-on-surface-variant md:flex">
                  <span>
                    父章节块 <span className="font-mono font-semibold tabular-nums text-on-surface">{parentChunks}</span>
                  </span>
                  <span className="h-2.5 w-px bg-outline-variant" />
                  <span>
                    子向量块 <span className="font-mono font-semibold tabular-nums text-on-surface">{childChunks}</span>
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      <DialogRoot
        open={editingKb !== null}
        onOpenChange={(open) => {
          if (!open) setEditingKb(null);
        }}
      >
        <DialogContent title="编辑知识库">
          <form
            className="space-y-4"
            onSubmit={(e) => {
              e.preventDefault();
              void handleUpdateKb();
            }}
          >
            <div>
              <label className="mb-1.5 block text-xs font-medium text-on-surface">
                知识库名称
              </label>
              <Input
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
                placeholder="例如：后端开发规范手册"
                maxLength={120}
                autoFocus
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs font-medium text-on-surface">
                用途说明（可选）
              </label>
              <Input
                value={editDesc}
                onChange={(e) => setEditDesc(e.target.value)}
                placeholder="简述包含的文档范围，辅助知识库助手检索"
                maxLength={500}
              />
            </div>
            <div className="flex justify-end gap-2 pt-2">
              <Button type="button" variant="outline" size="sm" onClick={() => setEditingKb(null)}>
                取消
              </Button>
              <Button
                type="submit"
                size="sm"
                disabled={!editName.trim() || updateKbMutation.isPending}
              >
                {updateKbMutation.isPending ? '保存中…' : '保存'}
              </Button>
            </div>
          </form>
        </DialogContent>
      </DialogRoot>

      <DialogRoot
        open={pendingDeleteKb !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDeleteKb(null);
        }}
      >
        <DialogContent
          title="确认删除知识库"
          description={
            pendingDeleteKb
              ? `删除知识库「${pendingDeleteKb.name}」将永久清除其下全部文档、父章节块及向量索引，此操作不可撤销`
              : undefined
          }
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteKb(null)}>
              取消
            </Button>
            <Button
              size="sm"
              variant="danger"
              disabled={deleteKbMutation.isPending}
              onClick={() => {
                if (!pendingDeleteKb) return;
                const target = pendingDeleteKb;
                setPendingDeleteKb(null);
                void handleDeleteKb(target);
              }}
            >
              确认删除
            </Button>
          </div>
        </DialogContent>
      </DialogRoot>
    </>
  );
}
