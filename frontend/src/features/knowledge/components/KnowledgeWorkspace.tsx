// 装配知识库导航、上传入库与库级策略配置，提供独立的召回测试入口（兼容桌面双栏与移动端上下布局）。

import { useCallback, useRef, useState, type FormEvent } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { useDropzone } from 'react-dropzone';
import {
  BookOpen,
  FlaskConical,
  Layers,
  Loader2,
  Settings2,
  UploadCloud,
} from 'lucide-react';
import { toast } from 'sonner';
import { useModelCatalog } from '@/features/models/api';
import type { ChunkStrategy, KnowledgeBaseItem, KnowledgeDocumentItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Select, type SelectOption } from '@/shared/components/ui/Select';
import { cn } from '@/shared/lib/cn';
import {
  useDeleteKnowledgeDocument,
  useKnowledgeBaseList,
  useUpdateKnowledgeConfig,
  useUploadKnowledgeDocument,
} from '../api';
import { DocumentIngestDialog } from './DocumentIngestDialog';
import { KnowledgeBaseSidebar } from './KnowledgeBaseSidebar';
import { KnowledgeDocumentList } from './KnowledgeDocumentList';
import { KnowledgeRetrievalSettings } from './KnowledgeRetrievalSettings';
import { KnowledgeRetrievePanel } from './KnowledgeRetrievePanel';

const CHUNK_STRATEGY_OPTIONS = [
  {
    value: 'parent_child_markdown',
    label: '父子分块（按章节层级切分）',
    description: '适用于带标题层级的文档，兼顾精准检索与完整上下文',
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
  const updateConfigMutation = useUpdateKnowledgeConfig();
  const uploadDocMutation = useUploadKnowledgeDocument();
  const deleteDocMutation = useDeleteKnowledgeDocument();

  const knowledgeBases: KnowledgeBaseItem[] = Array.isArray(kbListQuery.data)
    ? kbListQuery.data
    : [];

  const [selectedKbId, setSelectedKbId] = useState<string>('');
  const [tab, setTab] = useState<'documents' | 'settings' | 'retrieve'>('documents');
  const [chunkDraft, setChunkDraft] = useState<ChunkDraft>();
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
      <KnowledgeBaseSidebar
        knowledgeBases={knowledgeBases}
        activeKbId={activeKb?.kb_id}
        isLoading={kbListQuery.isLoading}
        onSelectKb={setSelectedKbId}
        onKnowledgeBaseDeleted={(kbId) => {
          onKnowledgeBaseDeleted(kbId);
          if (selectedKbId === kbId) {
            setSelectedKbId('');
          }
        }}
      />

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
                          <p className="mt-1.5 text-xs text-zinc-500">库中已有提交入库的文档，更换向量模型需重建索引</p>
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
                        <p className="text-xs text-zinc-500">确认入库时可使用这些默认设置</p>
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
                    支持 MD、TXT、PDF、Office 和图片，上传后可在文档列表中配置并确认入库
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
                <KnowledgeRetrievalSettings
                  kb={activeKb}
                  isUpdating={updateConfigMutation.isPending}
                  defaultReranker={defaultReranker}
                  rerankOptions={rerankOptions}
                  hasRerankModels={rerankModels.length > 0}
                  onPatchConfig={handlePatchConfig}
                />
              </Tabs.Content>

              <Tabs.Content value="retrieve" className="outline-none">
                <KnowledgeRetrievePanel
                  key={activeKb.kb_id}
                  kbId={activeKb.kb_id}
                  topK={activeKb.config.top_k}
                />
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
                ? `将删除已上传的原始文件「${pendingDeleteDoc.name}」`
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
