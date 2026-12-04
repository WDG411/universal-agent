// 装配知识库导航、上传入库与库级策略配置，提供独立的召回测试入口（兼容桌面双栏与移动端上下布局）。

import { useCallback, useRef, useState, type FormEvent } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { useDropzone } from 'react-dropzone';
import {
  BookOpen,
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
  useUpdateKnowledgeConfig,
  useUploadKnowledgeDocument,
} from '../api';
import { DocumentIngestDialog } from './DocumentIngestDialog';
import { KnowledgeDocumentList } from './KnowledgeDocumentList';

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

function ensureCurrentOption(options: SelectOption[], currentValue?: string, currentLabel = '未命名模型'): SelectOption[] {
  if (!currentValue || options.some((opt) => opt.value === currentValue)) {
    return options;
  }
  return [
    ...options,
    {
      value: currentValue,
      label: currentLabel,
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

export function KnowledgeWorkspace({ onKnowledgeBaseDeleted }: { onKnowledgeBaseDeleted: (kbId: string) => void }) {
  const modelCatalog = useModelCatalog();
  const kbListQuery = useKnowledgeBaseList();
  const createKbMutation = useCreateKnowledgeBase();
  const updateConfigMutation = useUpdateKnowledgeConfig();
  const deleteKbMutation = useDeleteKnowledgeBase();
  const uploadDocMutation = useUploadKnowledgeDocument();
  const deleteDocMutation = useDeleteKnowledgeDocument();
  const retrievePreviewMutation = useRetrievePreview();

  const knowledgeBases: KnowledgeBaseItem[] = Array.isArray(kbListQuery.data)
    ? kbListQuery.data
    : [];

  const [selectedKbId, setSelectedKbId] = useState<string>('');
  const [createOpen, setCreateOpen] = useState(false);
  const [newName, setNewName] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [tab, setTab] = useState<'documents' | 'settings' | 'retrieve'>('documents');
  const [retrieveQuery, setRetrieveQuery] = useState('');
  const [chunkDraft, setChunkDraft] = useState<ChunkDraft>();
  const [topKDraft, setTopKDraft] = useState<{ kbId: string; value: string }>();
  const [pendingDeleteKb, setPendingDeleteKb] = useState<KnowledgeBaseItem | null>(null);
  const [pendingDeleteDoc, setPendingDeleteDoc] = useState<KnowledgeDocumentItem | null>(null);
  const [ingestDocId, setIngestDocId] = useState<string>();

  const activeKb =
    knowledgeBases.find((item) => item.kb_id === selectedKbId) ?? knowledgeBases[0];
  const activeDocs = Array.isArray(activeKb?.documents) ? activeKb.documents : [];
  const ingestDoc = activeDocs.find((doc) => doc.doc_id === ingestDocId);
  const hasSubmittedDocuments = activeDocs.some((doc) => doc.status !== 'uploaded');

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
  const uploadDisabled = !activeKb || uploadDocMutation.isPending;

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
          toast.success(`「${doc.name}」已上传，待确认入库`);
        } catch (err) {
          const msg = err instanceof ApiError ? err.message : `「${file.name}」上传失败`;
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
      onKnowledgeBaseDeleted(kb.kb_id);
      if (selectedKbId === kb.kb_id) {
        setSelectedKbId('');
      }
      toast.info(`已删除知识库「${kb.name}」`);
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : '删除知识库失败');
    }
  }

  const latestConfigDraftRef = useRef<Record<string, KnowledgeBaseItem['config']>>({});
  const configQueueRef = useRef<Record<string, Promise<void>>>({});

  function handlePatchConfig(patch: Partial<KnowledgeBaseItem['config']>) {
    if (!activeKb) return;
    const kbId = activeKb.kb_id;
    const baseConfig = latestConfigDraftRef.current[kbId] ?? activeKb.config;
    const mergedConfig = { ...baseConfig, ...patch };
    latestConfigDraftRef.current[kbId] = mergedConfig;

    const prev = configQueueRef.current[kbId] ?? Promise.resolve();
    const next = prev
      .catch(() => undefined)
      .then(async () => {
        const updated = await updateConfigMutation.mutateAsync({
          kb_id: kbId,
          config: mergedConfig,
        });
        if (latestConfigDraftRef.current[kbId] === mergedConfig) {
          latestConfigDraftRef.current[kbId] = updated.config;
        }
      })
      .catch((err: unknown) => {
        if (latestConfigDraftRef.current[kbId] === mergedConfig) {
          delete latestConfigDraftRef.current[kbId];
        }
        toast.error(err instanceof ApiError ? err.message : '更新检索配置失败');
      })
      .finally(() => {
        if (configQueueRef.current[kbId] === next) {
          delete configQueueRef.current[kbId];
          if (latestConfigDraftRef.current[kbId] === mergedConfig) {
            delete latestConfigDraftRef.current[kbId];
          }
        }
      });
    configQueueRef.current[kbId] = next;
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

  const roles = modelCatalog.data?.role_options ?? [];
  const labelForModel = (id: string) => modelCatalog.data?.model_labels?.[id] ?? '未命名模型';
  const rerankRole = roles.find((item) => item.kind === 'rerank');
  const rerankModels = rerankRole?.models ?? [];
  const defaultReranker = rerankRole?.default_model && rerankModels.includes(rerankRole.default_model)
    ? rerankRole.default_model
    : rerankModels[0];
  const embeddingModels = roles.find((item) => item.kind === 'embedding')?.models ?? [];
  const rerankOptions = ensureCurrentOption(
    rerankModels.map((model) => ({ value: model, label: labelForModel(model) })), activeKb?.config.rerank_model,
    activeKb ? labelForModel(activeKb.config.rerank_model) : undefined,
  );
  const embeddingOptions = ensureCurrentOption(
    embeddingModels.map((model) => ({ value: model, label: labelForModel(model) })), activeKb?.config.embedding_model,
    activeKb ? labelForModel(activeKb.config.embedding_model) : undefined,
  );

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[#f8fafc] md:flex-row">
      {/* 知识库集合列表：移动端顶部可滚动区域，桌面端固定左侧栏 */}
      <div className="flex max-h-52 w-full shrink-0 flex-col border-b border-slate-200/85 bg-white md:h-full md:max-h-none md:w-72 md:border-r md:border-b-0">
        <div className="flex h-12 shrink-0 items-center justify-between border-b border-slate-100 px-3.5 md:h-14 md:px-4">
          <div className="flex items-center gap-2">
            <BookOpen className="h-4 w-4 text-blue-600" />
            <h2 className="text-sm font-semibold tracking-tight text-slate-900">知识库集合</h2>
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

        <div className="flex-1 space-y-1.5 overflow-y-auto p-2.5 md:p-3">
          {kbListQuery.isLoading && (
            <div className="space-y-2 p-1">
              {[1, 2].map((i) => (
                <div key={i} className="h-16 animate-pulse rounded-xl bg-zinc-100 md:h-20" />
              ))}
            </div>
          )}

          {!kbListQuery.isLoading && knowledgeBases.length === 0 && (
            <div className="px-3 py-6 text-center text-xs text-zinc-400 md:py-10">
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
                  'group relative cursor-pointer rounded-xl border p-2.5 transition-all md:p-3',
                  selected
                    ? 'border-blue-300/80 bg-blue-50/55 shadow-[0_2px_8px_rgba(37,99,235,0.06)] ring-1 ring-blue-500/15'
                    : 'border-slate-200/75 bg-white hover:border-slate-300 hover:bg-slate-50/60',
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
                    className="cursor-pointer rounded-md p-1 text-zinc-400 opacity-100 transition-all hover:bg-red-50 hover:text-red-600 md:opacity-0 md:group-hover:opacity-100"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
                <p className="mt-1 line-clamp-2 text-[11px] leading-relaxed text-zinc-500">
                  {kb.description || '未填写描述'}
                </p>
                <div className="mt-2 flex items-center gap-2 text-[10px] text-zinc-400 md:mt-2.5">
                  <span>{docs.length} 篇文档</span>
                  <span>·</span>
                  <span>{kb.config.hybrid_bm25 ? 'Dense + BM25' : 'Dense'}</span>
                </div>
                <div className="mt-2 hidden items-center gap-3 border-t border-zinc-100 pt-2 text-[10px] text-zinc-400 md:flex">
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
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto">
        {!activeKb ? (
          <div className="flex flex-1 flex-col items-center justify-center p-8 text-center">
            <BookOpen className="mb-3 h-8 w-8 text-zinc-300" />
            <p className="text-sm font-medium text-zinc-700">尚未创建或选择知识库</p>
            <p className="mt-1 text-xs text-zinc-400">点击「新建」创建第一个持久化文档集合</p>
          </div>
        ) : (
          <div className="mx-auto w-full max-w-4xl px-3.5 py-4 sm:px-6 md:px-7 md:py-6">
            <Tabs.Root
              value={tab}
              onValueChange={(v) => setTab(v as 'documents' | 'settings' | 'retrieve')}
            >
              <Tabs.List className="mb-4 flex max-w-full flex-nowrap gap-1 overflow-x-auto rounded-full bg-[#F1F5F9] p-1 text-xs font-medium [scrollbar-width:none] sm:mb-5 sm:inline-flex [&::-webkit-scrollbar]:hidden">
                <Tabs.Trigger
                  value="documents"
                  className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 whitespace-nowrap text-[#475569] transition-all hover:text-[#0F172A] data-[state=active]:bg-white data-[state=active]:text-[#1D4ED8] data-[state=active]:shadow-sm"
                >
                  <Layers className="h-3.5 w-3.5" />
                  <span>文档与切片 ({activeDocs.length})</span>
                </Tabs.Trigger>
                <Tabs.Trigger
                  value="settings"
                  className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 whitespace-nowrap text-[#475569] transition-all hover:text-[#0F172A] data-[state=active]:bg-white data-[state=active]:text-[#1D4ED8] data-[state=active]:shadow-sm"
                >
                  <Settings2 className="h-3.5 w-3.5" />
                  <span>检索策略</span>
                </Tabs.Trigger>
                <Tabs.Trigger
                  value="retrieve"
                  className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 whitespace-nowrap text-[#475569] transition-all hover:text-[#0F172A] data-[state=active]:bg-white data-[state=active]:text-[#1D4ED8] data-[state=active]:shadow-sm"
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
                      className="grid grid-cols-1 gap-4 rounded-2xl border border-zinc-200 bg-white p-4 sm:grid-cols-2 sm:gap-5 sm:p-5"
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
                          disabled={hasSubmittedDocuments || !embeddingModels.length}
                          options={embeddingOptions}
                          onValueChange={(value) => setChunkDraft({ ...chunkSettings, embeddingModel: value })}
                        />
                        {hasSubmittedDocuments && (
                          <p className="mt-1.5 text-xs text-zinc-500">库中已有提交入库的文档，更换向量模型需重建索引。</p>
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
                      <div className="flex flex-wrap items-center justify-between gap-3 sm:col-span-2">
                        <p className="text-xs text-zinc-500">确认入库时可使用这些默认设置。</p>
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
                    'flex cursor-pointer flex-col items-center justify-center rounded-2xl border-2 border-dashed px-4 py-6 text-center transition-all sm:px-6 sm:py-7',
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
                      : isDragActive
                        ? '松开鼠标上传文件'
                        : '拖拽文件到此处，或点击选择本地文档'}
                  </p>
                  <p className="mt-1 text-[11px] text-zinc-400">
                    支持 MD、TXT、PDF、Office 和图片。上传后可在文档列表中配置并确认入库。
                  </p>
                </div>

                <KnowledgeDocumentList
                  documents={activeDocs}
                  updatedAt={activeKb.updated_at}
                  ingestDisabled={updateConfigMutation.isPending}
                  deleting={deleteDocMutation.isPending}
                  onIngest={setIngestDocId}
                  onDelete={setPendingDeleteDoc}
                />
              </Tabs.Content>

              <Tabs.Content value="settings" className="outline-none">
                <div className="space-y-5 rounded-2xl border border-zinc-200/80 bg-white p-4 shadow-2xs sm:p-6">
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
                    <div className="flex items-center justify-between gap-4 py-2">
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

                    <div className="mt-3 flex items-center justify-between gap-4 py-2">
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
                        disabled={updateConfigMutation.isPending || (!activeKb.config.rerank_enabled && !defaultReranker)}
                        onCheckedChange={(checked) => handlePatchConfig({
                          rerank_enabled: checked,
                          rerank_model: checked ? defaultReranker : '',
                        })}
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
                <div className="rounded-2xl border border-zinc-200/80 bg-white p-4 shadow-2xs sm:p-5">
                  <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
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
                      className="h-9 shrink-0 px-4"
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
                            <div className="flex flex-wrap items-center gap-2 text-xs">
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

      {activeKb && ingestDoc && (
        <DocumentIngestDialog
          key={ingestDoc.doc_id}
          document={ingestDoc}
          defaults={activeKb.config}
          embeddingModel={labelForModel(activeKb.config.embedding_model)}
          onClose={() => setIngestDocId(undefined)}
        />
      )}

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
              ? pendingDeleteDoc.status === 'uploaded'
                ? `将删除已上传的原始文件「${pendingDeleteDoc.name}」。`
                : `移除文档「${pendingDeleteDoc.name}」将同步清理其父块与 Milvus 向量切片，是否继续？`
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
