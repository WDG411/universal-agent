import { useCallback, useState, type FormEvent } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { useDropzone } from 'react-dropzone';
import {
  BookOpen,
  FileText,
  FlaskConical,
  Layers,
  Loader2,
  Plus,
  Search,
  Settings2,
  Trash2,
  UploadCloud,
} from 'lucide-react';
import { toast } from 'sonner';
import { useModelCatalog } from '@/features/models/api';
import type { ChunkStrategy, KnowledgeBaseItem, KnowledgeDocumentItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot, DialogTrigger } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Select, type SelectOption } from '@/shared/components/ui/Select';
import { Switch } from '@/shared/components/ui/Switch';
import { cn } from '@/shared/lib/cn';
import {
  useCreateKnowledgeBase,
  useDeleteKnowledgeBase,
  useDeleteKnowledgeDocument,
  useKnowledgeBaseList,
  useRetrievePreview,
  useRetryKnowledgeDocument,
  useToggleKnowledgeDocument,
  useUpdateKnowledgeConfig,
  useUploadKnowledgeDocument,
} from '../api';
import { useKnowledgeStore } from '../store';

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function formatDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString('zh-CN', { hour12: false });
}

function statusBadge({ status, enabled, ingest_stage }: KnowledgeDocumentItem) {
  if (status === 'failed') {
    return { tone: 'red' as const, label: '入库失败' };
  }
  if (status === 'processing') {
    const label = ingest_stage === 'queued' ? '排队中' : ingest_stage === 'parsing' ? '解析中' : '索引中';
    return { tone: 'blue' as const, label };
  }
  return enabled
    ? { tone: 'green' as const, label: '已就绪' }
    : { tone: 'neutral' as const, label: '已停用' };
}

const CHUNK_STRATEGY_OPTIONS = [
  {
    value: 'parent_child_markdown',
    label: '父子分块（Markdown 标题父块 + 递归子块）',
    description: '子块写 Milvus 精准检索，命中后回 PostgreSQL 取完整章节父块',
  },
  {
    value: 'recursive_character',
    label: '固定窗口递归字符切分',
    description: '适用于无明确标题层级的纯文本资料',
  },
];

function ensureCurrentOption(options: SelectOption[], currentValue?: string): SelectOption[] {
  if (!currentValue || options.some((opt) => opt.value === currentValue)) {
    return options;
  }
  return [
    ...options,
    {
      value: currentValue,
      label: currentValue,
    },
  ];
}

type ChunkDraft = {
  kbId: string;
  strategy: ChunkStrategy;
  size: string;
  overlap: string;
  embeddingModel: string;
};

export function KnowledgeWorkspace() {
  const modelCatalog = useModelCatalog();
  const kbListQuery = useKnowledgeBaseList();
  const createKbMutation = useCreateKnowledgeBase();
  const updateConfigMutation = useUpdateKnowledgeConfig();
  const deleteKbMutation = useDeleteKnowledgeBase();
  const uploadDocMutation = useUploadKnowledgeDocument();
  const retryDocMutation = useRetryKnowledgeDocument();
  const toggleDocMutation = useToggleKnowledgeDocument();
  const deleteDocMutation = useDeleteKnowledgeDocument();
  const retrievePreviewMutation = useRetrievePreview();
  const removeDeletedKbFromThreads = useKnowledgeStore((s) => s.removeDeletedKbFromThreads);

  const knowledgeBases: KnowledgeBaseItem[] = Array.isArray(kbListQuery.data)
    ? kbListQuery.data
    : [];

  const [selectedKbId, setSelectedKbId] = useState<string>('');
  const [searchQuery, setSearchQuery] = useState('');
  const [createOpen, setCreateOpen] = useState(false);
  const [newName, setNewName] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [tab, setTab] = useState<'documents' | 'settings' | 'retrieve'>('documents');
  const [retrieveQuery, setRetrieveQuery] = useState('');
  const [chunkDraft, setChunkDraft] = useState<ChunkDraft>();
  const [topKDraft, setTopKDraft] = useState<{ kbId: string; value: string }>();
  const [pendingDeleteKb, setPendingDeleteKb] = useState<KnowledgeBaseItem | null>(null);
  const [pendingDeleteDoc, setPendingDeleteDoc] = useState<KnowledgeDocumentItem | null>(null);

  const activeKb =
    knowledgeBases.find((item) => item.kb_id === selectedKbId) ?? knowledgeBases[0];
  const activeDocs = Array.isArray(activeKb?.documents) ? activeKb.documents : [];

  const chunkSettings = activeKb && (chunkDraft?.kbId === activeKb.kb_id ? chunkDraft : {
    kbId: activeKb.kb_id,
    strategy: activeKb.config.chunk_strategy,
    size: String(activeKb.config.child_chunk_size),
    overlap: String(activeKb.config.child_chunk_overlap),
    embeddingModel: activeKb.config.embedding_model,
  });
  const hasChunkChanges = Boolean(activeKb && chunkSettings && (
    chunkSettings.strategy !== activeKb.config.chunk_strategy ||
    chunkSettings.size !== String(activeKb.config.child_chunk_size) ||
    chunkSettings.overlap !== String(activeKb.config.child_chunk_overlap) ||
    chunkSettings.embeddingModel !== activeKb.config.embedding_model
  ));
  const uploadDisabled = !activeKb || hasChunkChanges ||
    updateConfigMutation.isPending || uploadDocMutation.isPending;

  async function saveChunkSettings(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!activeKb || !chunkSettings || !hasChunkChanges || updateConfigMutation.isPending) return;
    try {
      await updateConfigMutation.mutateAsync({
        kb_id: activeKb.kb_id,
        config: {
          ...activeKb.config,
          chunk_strategy: chunkSettings.strategy,
          child_chunk_size: Number(chunkSettings.size),
          child_chunk_overlap: Number(chunkSettings.overlap),
          embedding_model: chunkSettings.embeddingModel,
        },
      });
      setChunkDraft(undefined);
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : '保存入库设置失败');
    }
  }

  const onDrop = useCallback(
    async (acceptedFiles: File[]) => {
      if (!activeKb || uploadDisabled || acceptedFiles.length === 0) return;

      for (const file of acceptedFiles) {
        try {
          const doc = await uploadDocMutation.mutateAsync({
            kbId: activeKb.kb_id,
            file,
          });
          toast.success(`「${doc.name}」已加入入库队列`);
        } catch (err) {
          const msg = err instanceof ApiError ? err.message : `「${file.name}」上传解析失败`;
          toast.error(msg);
        }
      }
    },
    [activeKb, uploadDisabled, uploadDocMutation],
  );

  const { getRootProps, getInputProps, isDragActive } = useDropzone({
    onDrop: (files) => void onDrop(files),
    disabled: uploadDisabled,
    accept: {
      'application/pdf': ['.pdf'],
      'text/markdown': ['.md', '.markdown'],
      'text/plain': ['.txt'],
      'application/msword': ['.doc'],
      'application/vnd.openxmlformats-officedocument.wordprocessingml.document': ['.docx'],
      'application/vnd.ms-powerpoint': ['.ppt'],
      'application/vnd.openxmlformats-officedocument.presentationml.presentation': ['.pptx'],
      'image/png': ['.png'],
      'image/jpeg': ['.jpg', '.jpeg'],
    },
  });

  async function handleCreateKb() {
    if (!newName.trim()) return;
    try {
      const created = await createKbMutation.mutateAsync({
        name: newName.trim(),
        description: newDesc.trim(),
      });
      setSelectedKbId(created.kb_id);
      setNewName('');
      setNewDesc('');
      setCreateOpen(false);
      toast.success(`知识库「${created.name}」已创建`);
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : '创建知识库失败');
    }
  }

  async function handleDeleteKb(kb: KnowledgeBaseItem) {
    try {
      await deleteKbMutation.mutateAsync({ kb_id: kb.kb_id });
      removeDeletedKbFromThreads(kb.kb_id);
      if (selectedKbId === kb.kb_id) {
        setSelectedKbId('');
      }
      toast.info(`已删除知识库「${kb.name}」`);
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : '删除知识库失败');
    }
  }

  function handlePatchConfig(patch: Partial<KnowledgeBaseItem['config']>) {
    if (!activeKb) return;
    updateConfigMutation.mutate(
      {
        kb_id: activeKb.kb_id,
        config: { ...activeKb.config, ...patch },
      },
      {
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '更新检索配置失败');
        },
      },
    );
  }

  async function handleRetrieveTest() {
    if (!activeKb || !retrieveQuery.trim()) return;
    try {
      await retrievePreviewMutation.mutateAsync({
        query: retrieveQuery.trim(),
        kb_ids: [activeKb.kb_id],
        top_k: activeKb.config.top_k,
      });
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : '召回测试失败');
    }
  }

  const filteredDocuments = activeDocs.filter((doc) =>
    doc.name.toLowerCase().includes(searchQuery.trim().toLowerCase()),
  );

  const roles = modelCatalog.data?.role_options ?? [];
  const rerankModels = roles.find((item) => item.kind === 'rerank')?.models ?? [];
  const embeddingModels = roles.find((item) => item.kind === 'embedding')?.models ?? [];
  const rerankOptions = ensureCurrentOption(
    rerankModels.map((model) => ({ value: model, label: model })), activeKb?.config.rerank_model,
  );
  const embeddingOptions = ensureCurrentOption(
    embeddingModels.map((model) => ({ value: model, label: model })), activeKb?.config.embedding_model,
  );

  return (
    <section className="flex h-full min-w-0 flex-1 overflow-hidden bg-[#fbfbfb]">
      {/* 左侧知识库集合列表 */}
      <div className="flex h-full w-72 shrink-0 flex-col border-r border-zinc-200/80 bg-white">
        <div className="flex h-13 items-center justify-between border-b border-zinc-100 px-4">
          <div className="flex items-center gap-2">
            <BookOpen className="h-4 w-4 text-zinc-800" />
            <h2 className="text-sm font-semibold tracking-tight text-zinc-900">知识库集合</h2>
          </div>

          <DialogRoot open={createOpen} onOpenChange={setCreateOpen}>
            <DialogTrigger asChild>
              <Button size="sm" className="h-7 rounded-lg px-2.5 text-xs">
                <Plus className="h-3.5 w-3.5" />
                新建
              </Button>
            </DialogTrigger>
            <DialogContent
              title="新建知识库"
              description="创建独立的领域文档空间，支持父子分块持久化（PostgreSQL + Milvus 3.0）。"
            >
              <div className="space-y-4">
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-zinc-700">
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
                  <label className="mb-1.5 block text-xs font-medium text-zinc-700">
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

        <div className="flex-1 space-y-1.5 overflow-y-auto p-3">
          {kbListQuery.isLoading && (
            <div className="space-y-2 p-1">
              {[1, 2].map((i) => (
                <div key={i} className="h-20 animate-pulse rounded-xl bg-zinc-100" />
              ))}
            </div>
          )}

          {!kbListQuery.isLoading && knowledgeBases.length === 0 && (
            <div className="px-3 py-10 text-center text-xs text-zinc-400">
              暂无知识库，点击右上角「新建」
            </div>
          )}

          {knowledgeBases.map((kb) => {
            const selected = activeKb?.kb_id === kb.kb_id;
            const docs = Array.isArray(kb.documents) ? kb.documents : [];
            const parentChunks = docs.reduce((acc, d) => acc + d.parent_chunks, 0);
            const childChunks = docs.reduce((acc, d) => acc + d.child_chunks, 0);
            return (
              <div
                key={kb.kb_id}
                onClick={() => setSelectedKbId(kb.kb_id)}
                className={cn(
                  'group relative rounded-xl border p-3 transition-all cursor-pointer',
                  selected
                    ? 'border-zinc-900/20 bg-zinc-50/90 shadow-2xs ring-1 ring-zinc-900/5'
                    : 'border-zinc-200/70 bg-white hover:border-zinc-300 hover:bg-zinc-50/40',
                )}
              >
                <div className="flex items-start justify-between gap-2">
                  <span className="truncate text-xs font-semibold text-zinc-900">{kb.name}</span>
                  <button
                    type="button"
                    title="删除知识库"
                    onClick={(e) => {
                      e.stopPropagation();
                      setPendingDeleteKb(kb);
                    }}
                    className="rounded-md p-1 text-zinc-400 opacity-0 transition-all group-hover:opacity-100 hover:bg-red-50 hover:text-red-600 cursor-pointer"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
                <p className="mt-1 line-clamp-2 text-[11px] leading-relaxed text-zinc-500">
                  {kb.description || '未填写描述'}
                </p>
                <div className="mt-2.5 flex items-center gap-2 text-[10px] text-zinc-400">
                  <span>{docs.length} 篇文档</span>
                  <span>·</span>
                  <span>{kb.config.hybrid_bm25 ? 'Dense + BM25' : 'Dense'}</span>
                </div>
                <div className="mt-2 flex items-center gap-3 border-t border-zinc-100 pt-2 text-[10px] text-zinc-400">
                  <span>
                    父章节块 <span className="font-semibold text-zinc-700">{parentChunks}</span>
                  </span>
                  <span className="h-2.5 w-px bg-zinc-200" />
                  <span>
                    子向量块 <span className="font-semibold text-zinc-700">{childChunks}</span>
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 右侧知识库详情、分块配置与召回测试 */}
      <div className="flex min-w-0 flex-1 flex-col overflow-y-auto">
        {!activeKb ? (
          <div className="flex flex-1 flex-col items-center justify-center p-8 text-center">
            <BookOpen className="mb-3 h-8 w-8 text-zinc-300" />
            <p className="text-sm font-medium text-zinc-700">尚未创建或选择知识库</p>
            <p className="mt-1 text-xs text-zinc-400">点击左上角「新建」创建第一个持久化文档集合</p>
          </div>
        ) : (
          <div className="mx-auto w-full max-w-4xl px-7 py-6">
            <Tabs.Root
              value={tab}
              onValueChange={(v) => setTab(v as 'documents' | 'settings' | 'retrieve')}
            >
              <Tabs.List className="mb-5 inline-flex rounded-xl bg-zinc-200/60 p-1 text-xs font-medium">
                <Tabs.Trigger
                  value="documents"
                  className="inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-zinc-600 transition-all data-[state=active]:bg-white data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer"
                >
                  <Layers className="h-3.5 w-3.5" />
                  <span>文档与切片 ({activeDocs.length})</span>
                </Tabs.Trigger>
                <Tabs.Trigger
                  value="settings"
                  className="inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-zinc-600 transition-all data-[state=active]:bg-white data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer"
                >
                  <Settings2 className="h-3.5 w-3.5" />
                  <span>检索策略</span>
                </Tabs.Trigger>
                <Tabs.Trigger
                  value="retrieve"
                  className="inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-zinc-600 transition-all data-[state=active]:bg-white data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer"
                >
                  <FlaskConical className="h-3.5 w-3.5" />
                  <span>召回测试</span>
                </Tabs.Trigger>
              </Tabs.List>

              <Tabs.Content value="documents" className="space-y-4 outline-none">
                {chunkSettings && (
                  <form onSubmit={(event) => void saveChunkSettings(event)}>
                    <fieldset
                      disabled={updateConfigMutation.isPending || uploadDocMutation.isPending}
                      className="grid grid-cols-1 gap-5 rounded-2xl border border-zinc-200 bg-white p-5 sm:grid-cols-2"
                    >
                      <div>
                        <div className="mb-1.5 text-xs font-medium text-zinc-700">文档切分模式</div>
                        <Select
                          value={chunkSettings.strategy}
                          onValueChange={(value) =>
                            setChunkDraft({ ...chunkSettings, strategy: value as ChunkStrategy })
                          }
                          options={CHUNK_STRATEGY_OPTIONS}
                        />
                      </div>
                      <div>
                        <div className="mb-1.5 text-xs font-medium text-zinc-700">向量模型</div>
                        <Select
                          value={chunkSettings.embeddingModel}
                          disabled={activeDocs.length > 0 || !embeddingModels.length}
                          options={embeddingOptions}
                          onValueChange={(value) => setChunkDraft({ ...chunkSettings, embeddingModel: value })}
                        />
                        {activeDocs.length > 0 && (
                          <p className="mt-1.5 text-xs text-zinc-500">已有文档，更换向量模型需重建索引。</p>
                        )}
                      </div>
                      <label className="text-xs font-medium text-zinc-700">
                        子块最大长度
                        <Input
                          className="mt-1.5"
                          type="number"
                          min={128}
                          max={2000}
                          required
                          value={chunkSettings.size}
                          onChange={(event) => setChunkDraft({ ...chunkSettings, size: event.target.value })}
                        />
                      </label>
                      <label className="text-xs font-medium text-zinc-700">
                        子块重叠长度
                        <Input
                          className="mt-1.5"
                          type="number"
                          min={0}
                          max={500}
                          required
                          value={chunkSettings.overlap}
                          onChange={(event) => setChunkDraft({ ...chunkSettings, overlap: event.target.value })}
                        />
                      </label>
                      <div className="flex items-center justify-between gap-3 sm:col-span-2">
                        <p className="text-xs text-zinc-500">分块设置用于以后上传的文档。</p>
                        <Button type="submit" size="sm" disabled={!hasChunkChanges}>
                          {updateConfigMutation.isPending ? '保存中…' : '保存入库设置'}
                        </Button>
                      </div>
                    </fieldset>
                  </form>
                )}
                <div
                  {...getRootProps()}
                  className={cn(
                    'flex flex-col items-center justify-center rounded-2xl border-2 border-dashed px-6 py-7 text-center transition-all cursor-pointer',
                    uploadDisabled && 'pointer-events-none opacity-65',
                    isDragActive
                      ? 'border-indigo-500 bg-indigo-50/60'
                      : 'border-zinc-200 bg-white hover:border-zinc-300 hover:bg-zinc-50/50',
                  )}
                >
                  <input {...getInputProps()} />
                  <div className="mb-2.5 flex h-10 w-10 items-center justify-center rounded-xl bg-zinc-100 text-zinc-700">
                    {uploadDocMutation.isPending ? (
                      <Loader2 className="h-5 w-5 animate-spin text-indigo-600" />
                    ) : (
                      <UploadCloud className="h-5 w-5" />
                    )}
                  </div>
                  <p className="text-xs font-medium text-zinc-800">
                    {uploadDocMutation.isPending
                      ? '正在上传原始文件…'
                      : updateConfigMutation.isPending
                        ? '正在保存设置…'
                        : hasChunkChanges
                          ? '保存分块设置后即可上传'
                          : isDragActive
                            ? '松开鼠标上传并加入队列'
                            : '拖拽文件到此处，或点击选择本地文档'}
                  </p>
                  <p className="mt-1 text-[11px] text-zinc-400">
                    支持 MD、TXT、PDF、Office 和图片。上传完成后可离开页面，系统会在后台分批解析并入库。
                  </p>
                </div>

                <div className="overflow-hidden rounded-2xl border border-zinc-200/80 bg-white shadow-2xs">
                  <div className="flex items-center justify-between border-b border-zinc-100 px-4 py-2.5">
                    <div className="relative w-64">
                      <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-zinc-400" />
                      <input
                        value={searchQuery}
                        onChange={(e) => setSearchQuery(e.target.value)}
                        placeholder="筛选文档名称..."
                        className="h-7 w-full rounded-lg bg-zinc-50 pr-2.5 pl-8 text-xs text-zinc-800 placeholder:text-zinc-400 focus:bg-zinc-100/80 focus:outline-none"
                      />
                    </div>
                    <span className="text-[11px] text-zinc-400">
                      最近更新：{formatDateTime(activeKb.updated_at)}
                    </span>
                  </div>

                  {filteredDocuments.length === 0 ? (
                    <div className="py-10 text-center text-xs text-zinc-400">暂无匹配文档</div>
                  ) : (
                    <div className="divide-y divide-zinc-100">
                      {filteredDocuments.map((doc) => {
                        const badge = statusBadge(doc);
                        return (
                          <div
                            key={doc.doc_id}
                            className="flex items-center justify-between gap-4 px-4 py-3 text-xs transition-colors hover:bg-zinc-50/60"
                          >
                            <div className="flex min-w-0 items-center gap-3">
                              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-zinc-200/80 bg-zinc-50 text-zinc-600">
                                <FileText className="h-4 w-4" />
                              </div>
                              <div className="min-w-0">
                                <div className="truncate font-medium text-zinc-900">{doc.name}</div>
                                <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-zinc-400">
                                  <span>{doc.file_type}</span>
                                  <span>·</span>
                                  <span>{formatBytes(doc.size_bytes)}</span>
                                  <span>·</span>
                                  <span>
                                    {doc.parent_chunks} 父块 / {doc.child_chunks} 子块
                                  </span>
                                  <span>·</span>
                                  <span>{formatDateTime(doc.uploaded_at)}</span>
                                </div>
                                {doc.pages_done != null && doc.pages_total != null && (
                                  <div className="mt-1 text-[11px] text-zinc-500">
                                    已解析 {doc.pages_done} / {doc.pages_total} 页
                                  </div>
                                )}
                                {doc.error_message && (
                                  <div className="mt-1 text-[11px] text-red-600">
                                    {doc.error_message}
                                  </div>
                                )}
                              </div>
                            </div>

                            <div className="flex shrink-0 items-center gap-3">
                              <Badge tone={badge.tone}>{badge.label}</Badge>
                              {doc.status === 'failed' && (
                                <Button
                                  size="sm"
                                  variant="outline"
                                  disabled={retryDocMutation.isPending}
                                  onClick={() => retryDocMutation.mutate(
                                    { doc_id: doc.doc_id },
                                    {
                                      onError: (err) => toast.error(err instanceof ApiError ? err.message : '重新入队失败'),
                                    },
                                  )}
                                >
                                  重试入库
                                </Button>
                              )}
                              <Switch
                                checked={doc.enabled}
                                disabled={doc.status !== 'ready' || toggleDocMutation.isPending}
                                onCheckedChange={(checked) =>
                                  toggleDocMutation.mutate(
                                    {
                                      doc_id: doc.doc_id,
                                      enabled: checked,
                                    },
                                    {
                                      onError: (err) =>
                                        toast.error(
                                          err instanceof ApiError ? err.message : '切换文档状态失败',
                                        ),
                                    },
                                  )
                                }
                              />
                              <button
                                type="button"
                                title="移除文档"
                                disabled={doc.status === 'processing' || deleteDocMutation.isPending}
                                onClick={() => setPendingDeleteDoc(doc)}
                                className="rounded-lg p-1.5 text-zinc-400 transition-colors hover:bg-red-50 hover:text-red-600 cursor-pointer"
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </button>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              </Tabs.Content>

              <Tabs.Content value="settings" className="outline-none">
                <div className="space-y-5 rounded-2xl border border-zinc-200/80 bg-white p-6 shadow-2xs">
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div className="text-xs font-semibold text-zinc-900">多查询检索</div>
                      <p className="mt-0.5 text-[11px] text-zinc-500">
                        改写术语或拆分复合问题，和原问题一起检索。开启后会增加一次模型调用。
                      </p>
                    </div>
                    <Switch
                      aria-label="多查询检索"
                      checked={activeKb.config.query_strategy === 'multi_query'}
                      disabled={updateConfigMutation.isPending}
                      onCheckedChange={(checked) =>
                        handlePatchConfig({ query_strategy: checked ? 'multi_query' : 'single' })
                      }
                    />
                  </div>
                  <div className="border-t border-zinc-100 pt-4">
                    <div className="flex items-center justify-between py-2">
                      <div>
                        <div className="text-xs font-semibold text-zinc-900">
                          开启 Milvus 稠密向量 + 中文 BM25 双路混合检索
                        </div>
                        <div className="mt-0.5 text-[11px] text-zinc-500">
                          兼顾语义相似性与专业术语精确字面匹配（BM25BuiltInFunction chinese）
                        </div>
                      </div>
                      <Switch
                        checked={activeKb.config.hybrid_bm25}
                        onCheckedChange={(checked) => handlePatchConfig({ hybrid_bm25: checked })}
                      />
                    </div>

                    <div className="mt-3 flex items-center justify-between py-2">
                      <div>
                        <div className="text-xs font-semibold text-zinc-900">
                          开启 Cross-Encoder 精排重打分 (Rerank)
                        </div>
                        <div className="mt-0.5 text-[11px] text-zinc-500">
                          用原问题精排来自已启用文档的候选，返回前 {activeKb.config.top_k} 个父块。
                        </div>
                      </div>
                      <Switch
                        checked={activeKb.config.rerank_enabled}
                        onCheckedChange={(checked) =>
                          handlePatchConfig({ rerank_enabled: checked })
                        }
                      />
                    </div>

                    <div className="mt-3 grid grid-cols-1 gap-4 sm:grid-cols-2">
                      {activeKb.config.rerank_enabled && (
                        <div>
                          <label className="mb-1.5 block text-xs font-medium text-zinc-700">
                            Rerank 精排模型
                          </label>
                          <Select
                            value={activeKb.config.rerank_model}
                            disabled={updateConfigMutation.isPending || !rerankModels.length}
                            onValueChange={(val) => handlePatchConfig({ rerank_model: val })}
                            options={rerankOptions}
                          />
                        </div>
                      )}
                      <div>
                        <label className="mb-1.5 block text-xs font-medium text-zinc-700">
                          最终召回父块数 (Top-K)
                        </label>
                        <div className="flex items-center gap-2">
                          <Input
                            type="number"
                            min={1}
                            max={20}
                            value={
                              topKDraft?.kbId === activeKb.kb_id
                                ? topKDraft.value
                                : String(activeKb.config.top_k)
                            }
                            onChange={(e) =>
                              setTopKDraft({ kbId: activeKb.kb_id, value: e.target.value })
                            }
                            onBlur={() => {
                              if (topKDraft?.kbId !== activeKb.kb_id) return;
                              const clamped = Math.min(20, Math.max(1, Number(topKDraft.value) || 4));
                              setTopKDraft(undefined);
                              if (clamped !== activeKb.config.top_k) {
                                handlePatchConfig({ top_k: clamped });
                              }
                            }}
                            onKeyDown={(e) => {
                              if (e.nativeEvent.isComposing) return;
                              if (e.key === 'Enter') {
                                e.currentTarget.blur();
                              }
                            }}
                          />
                        </div>
                      </div>
                    </div>
                  </div>
                </div>
              </Tabs.Content>

              <Tabs.Content value="retrieve" className="space-y-4 outline-none">
                <div className="rounded-2xl border border-zinc-200/80 bg-white p-5 shadow-2xs">
                  <div className="flex items-center gap-2.5">
                    <Input
                      value={retrieveQuery}
                      onChange={(e) => setRetrieveQuery(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === 'Enter') {
                          void handleRetrieveTest();
                        }
                      }}
                      placeholder="输入问题，按当前知识库策略检索"
                      className="flex-1"
                    />
                    <Button
                      size="sm"
                      disabled={!retrieveQuery.trim() || retrievePreviewMutation.isPending}
                      onClick={() => void handleRetrieveTest()}
                      className="h-9 px-4"
                    >
                      {retrievePreviewMutation.isPending ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Search className="h-3.5 w-3.5" />
                      )}
                      <span>执行检索</span>
                    </Button>
                  </div>
                </div>

                {retrievePreviewMutation.data && (
                  <div className="space-y-3">
                    {retrievePreviewMutation.data.length === 0 ? (
                      <div className="rounded-2xl border border-zinc-200/80 bg-white py-10 text-center text-xs text-zinc-400">
                        未在当前启用的文档中检索到匹配父块
                      </div>
                    ) : (
                      retrievePreviewMutation.data.map((chunk, idx) => (
                        <div
                          key={chunk.parent_id}
                          className="rounded-2xl border border-zinc-200/80 bg-white p-4 shadow-2xs"
                        >
                          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
                            <div className="flex items-center gap-2 text-xs">
                              <Badge tone="blue">#{idx + 1}</Badge>
                              <span className="font-semibold text-zinc-900">{chunk.file_name}</span>
                              {(chunk.section_path ?? []).length > 0 && (
                                <span className="text-[11px] text-zinc-500">
                                  {(chunk.section_path ?? []).join(' > ')}
                                </span>
                              )}
                            </div>
                            <span className="rounded-md bg-emerald-50 px-2 py-0.5 font-mono text-[11px] font-medium text-emerald-700">
                              score: {chunk.score.toFixed(4)}
                            </span>
                          </div>
                          <p className="text-xs leading-relaxed whitespace-pre-wrap text-zinc-700">
                            {chunk.content}
                          </p>
                        </div>
                      ))
                    )}
                  </div>
                )}
              </Tabs.Content>
            </Tabs.Root>
          </div>
        )}
      </div>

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
              ? `删除知识库「${pendingDeleteKb.name}」将永久清除其下全部文档、父章节块及向量索引，此操作不可撤销。`
              : undefined
          }
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteKb(null)}>
              取消
            </Button>
            <Button
              size="sm"
              disabled={deleteKbMutation.isPending}
              className="bg-red-600 text-white hover:bg-red-700"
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

      <DialogRoot
        open={pendingDeleteDoc !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDeleteDoc(null);
        }}
      >
        <DialogContent
          title="确认移除文档"
          description={
            pendingDeleteDoc
              ? `移除文档「${pendingDeleteDoc.name}」将同步清理其父块与 Milvus 向量切片，是否继续？`
              : undefined
          }
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteDoc(null)}>
              取消
            </Button>
            <Button
              size="sm"
              disabled={deleteDocMutation.isPending}
              className="bg-red-600 text-white hover:bg-red-700"
              onClick={() => {
                if (!pendingDeleteDoc) return;
                const target = pendingDeleteDoc;
                setPendingDeleteDoc(null);
                deleteDocMutation.mutate(
                  { doc_id: target.doc_id },
                  {
                    onSuccess: () => toast.info(`已删除文档「${target.name}」`),
                    onError: (err) =>
                      toast.error(err instanceof ApiError ? err.message : '删除文档失败'),
                  },
                );
              }}
            >
              确认移除
            </Button>
          </div>
        </DialogContent>
      </DialogRoot>
    </section>
  );
}
