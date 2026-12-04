// 装配知识库导航、上传入库与库级策略配置，提供独立的召回测试入口。

import { useCallback, useState, type FormEvent , useRef} from 'react';  // 使用 React 的状态和生命周期能力。
import * as Tabs from '@radix-ui/react-tabs';  // 借用无障碍控件基元及其交互语义。
import { useDropzone } from 'react-dropzone';  // 处理拖入文件和选择文件的输入交互。
import {  // 导入下方列出的共享依赖。
  BookOpen,  // 补全当前数据结构或表达式的这一项。
  FlaskConical,  // 补全当前数据结构或表达式的这一项。
  Layers,  // 补全当前数据结构或表达式的这一项。
  Loader2,  // 补全当前数据结构或表达式的这一项。
  Plus,  // 补全当前数据结构或表达式的这一项。
  Search,  // 补全当前数据结构或表达式的这一项。
  Settings2,  // 补全当前数据结构或表达式的这一项。
  Trash2,  // 补全当前数据结构或表达式的这一项。
  UploadCloud,  // 补全当前数据结构或表达式的这一项。
} from 'lucide-react';  // 使用这段固定文本、标签或类名。
import { toast } from 'sonner';  // 向用户显示异步操作反馈。
import { useModelCatalog } from '@/features/models/api';  // 引入 @/features/models/api 提供的能力。
import type { ChunkStrategy, KnowledgeBaseItem, KnowledgeDocumentItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { ApiError } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { Badge } from '@/shared/components/ui/Badge';  // 引入 @/shared/components/ui/Badge 提供的能力。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { DialogContent, DialogRoot, DialogTrigger } from '@/shared/components/ui/Dialog';  // 引入 @/shared/components/ui/Dialog 提供的能力。
import { Input } from '@/shared/components/ui/Input';  // 引入 @/shared/components/ui/Input 提供的能力。
import { Select, type SelectOption } from '@/shared/components/ui/Select';  // 引入 @/shared/components/ui/Select 提供的能力。
import { Switch } from '@/shared/components/ui/Switch';  // 引入 @/shared/components/ui/Switch 提供的能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。
import {  // 导入下方列出的共享依赖。
  useCreateKnowledgeBase,  // 补全当前数据结构或表达式的这一项。
  useDeleteKnowledgeBase,  // 补全当前数据结构或表达式的这一项。
  useDeleteKnowledgeDocument,  // 补全当前数据结构或表达式的这一项。
  useKnowledgeBaseList,  // 补全当前数据结构或表达式的这一项。
  useRetrievePreview,  // 补全当前数据结构或表达式的这一项。
  useUpdateKnowledgeConfig,  // 补全当前数据结构或表达式的这一项。
  useUploadKnowledgeDocument,  // 补全当前数据结构或表达式的这一项。
} from '../api';  // 使用这段固定文本、标签或类名。
import { DocumentIngestDialog } from './DocumentIngestDialog';  // 引入 ./DocumentIngestDialog 提供的能力。
import { KnowledgeDocumentList } from './KnowledgeDocumentList';  // 引入 ./KnowledgeDocumentList 提供的能力。

const CHUNK_STRATEGY_OPTIONS = [  // 计算或保存 CHUNK_STRATEGY_OPTIONS。
  {  // 结束或衔接当前声明、表达式或组件参数。
    value: 'parent_child_markdown',  // 记录控件的当前值。
    label: '父子分块（Markdown 标题父块 + 递归子块）',  // 提供 label 的值或类型约束。
    description: '子块写 Milvus 精准检索，命中后回 PostgreSQL 取完整章节父块',  // 记录补充控件或业务信息的说明。
  },  // 结束或衔接当前声明、表达式或组件参数。
  {  // 结束或衔接当前声明、表达式或组件参数。
    value: 'recursive_character',  // 记录控件的当前值。
    label: '固定窗口递归字符切分',  // 提供 label 的值或类型约束。
    description: '适用于无明确标题层级的纯文本资料',  // 记录补充控件或业务信息的说明。
  },  // 结束或衔接当前声明、表达式或组件参数。
];  // 结束或衔接当前声明、表达式或组件参数。

// 模型目录变化时仍保留展示已保存的当前值。
function ensureCurrentOption(options: SelectOption[], currentValue?: string, currentLabel = '未命名模型'): SelectOption[] {  // 声明 ensureCurrentOption 的调用入口及其输入约定。
  if (!currentValue || options.some((opt) => opt.value === currentValue)) {  // 仅在当前条件满足时执行后续逻辑。
    return options;  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return [  // 以当前分支的结果结束本步骤。
    ...options,  // 展开已有属性，供当前对象或组件复用。
    {  // 结束或衔接当前声明、表达式或组件参数。
      value: currentValue,  // 记录控件的当前值。
      label: currentLabel,  // 提供 label 的值或类型约束。
    },  // 结束或衔接当前声明、表达式或组件参数。
  ];  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

type ChunkDraft = {  // 声明 ChunkDraft 的调用入口及其输入约定。
  kbId: string;  // 提供 kbId 的值或类型约束。
  strategy: ChunkStrategy;  // 提供 strategy 的值或类型约束。
  size: string;  // 提供 size 的值或类型约束。
  overlap: string;  // 提供 overlap 的值或类型约束。
  embeddingModel: string;  // 提供 embeddingModel 的值或类型约束。
};  // 结束或衔接当前声明、表达式或组件参数。

export function KnowledgeWorkspace({ onKnowledgeBaseDeleted }: { onKnowledgeBaseDeleted: (kbId: string) => void }) {  // 声明 KnowledgeWorkspace 的调用入口及其输入约定。
  const modelCatalog = useModelCatalog();  // 从 Hook 取得并跟踪 modelCatalog。
  const kbListQuery = useKnowledgeBaseList();  // 从 Hook 取得并跟踪 kbListQuery。
  const createKbMutation = useCreateKnowledgeBase();  // 从 Hook 取得并跟踪 createKbMutation。
  const updateConfigMutation = useUpdateKnowledgeConfig();  // 从 Hook 取得并跟踪 updateConfigMutation。
  const deleteKbMutation = useDeleteKnowledgeBase();  // 从 Hook 取得并跟踪 deleteKbMutation。
  const uploadDocMutation = useUploadKnowledgeDocument();  // 从 Hook 取得并跟踪 uploadDocMutation。
  const deleteDocMutation = useDeleteKnowledgeDocument();  // 从 Hook 取得并跟踪 deleteDocMutation。
  const retrievePreviewMutation = useRetrievePreview();  // 从 Hook 取得并跟踪 retrievePreviewMutation。

  const knowledgeBases: KnowledgeBaseItem[] = Array.isArray(kbListQuery.data)  // 计算或保存 knowledgeBases。
    ? kbListQuery.data  // 补全当前数据结构或表达式的这一项。
    : [];  // 补全当前数据结构或表达式的这一项。

  const [selectedKbId, setSelectedKbId] = useState<string>('');  // 从 Hook 取得并跟踪 selectedKbId。
  const [createOpen, setCreateOpen] = useState(false);  // 从 Hook 取得并跟踪 createOpen。
  const [newName, setNewName] = useState('');  // 从 Hook 取得并跟踪 newName。
  const [newDesc, setNewDesc] = useState('');  // 从 Hook 取得并跟踪 newDesc。
  const [tab, setTab] = useState<'documents' | 'settings' | 'retrieve'>('documents');  // 从 Hook 取得并跟踪 tab。
  const [retrieveQuery, setRetrieveQuery] = useState('');  // 从 Hook 取得并跟踪 retrieveQuery。
  const [chunkDraft, setChunkDraft] = useState<ChunkDraft>();  // 从 Hook 取得并跟踪 chunkDraft。
  const [topKDraft, setTopKDraft] = useState<{ kbId: string; value: string }>();  // 从 Hook 取得并跟踪 topKDraft。
  const [pendingDeleteKb, setPendingDeleteKb] = useState<KnowledgeBaseItem | null>(null);  // 从 Hook 取得并跟踪 pendingDeleteKb。
  const [pendingDeleteDoc, setPendingDeleteDoc] = useState<KnowledgeDocumentItem | null>(null);  // 从 Hook 取得并跟踪 pendingDeleteDoc。
  const [ingestDocId, setIngestDocId] = useState<string>();  // 从 Hook 取得并跟踪 ingestDocId。

  const activeKb =  // 计算或保存 activeKb。
    knowledgeBases.find((item) => item.kb_id === selectedKbId) ?? knowledgeBases[0];  // 执行 knowledgeBases.find，更新或消费当前数据。
  const activeDocs = Array.isArray(activeKb?.documents) ? activeKb.documents : [];  // 计算或保存 activeDocs。
  const ingestDoc = activeDocs.find((doc) => doc.doc_id === ingestDocId);  // 计算或保存 ingestDoc。
  // 确认过入库的文件会影响向量模型变更；纯上传草稿只占原文件。
  const hasSubmittedDocuments = activeDocs.some((doc) => doc.status !== 'uploaded');  // 计算或保存 hasSubmittedDocuments。

  const chunkSettings = activeKb && (chunkDraft?.kbId === activeKb.kb_id ? chunkDraft : {  // 计算或保存 chunkSettings。
    kbId: activeKb.kb_id,  // 提供 kbId 的值或类型约束。
    strategy: activeKb.config.chunk_strategy,  // 提供 strategy 的值或类型约束。
    size: String(activeKb.config.child_chunk_size),  // 提供 size 的值或类型约束。
    overlap: String(activeKb.config.child_chunk_overlap),  // 提供 overlap 的值或类型约束。
    embeddingModel: activeKb.config.embedding_model,  // 提供 embeddingModel 的值或类型约束。
  });  // 结束或衔接当前声明、表达式或组件参数。
  const hasChunkChanges = Boolean(activeKb && chunkSettings && (  // 计算或保存 hasChunkChanges。
    chunkSettings.strategy !== activeKb.config.chunk_strategy ||  // 补全当前数据结构或表达式的这一项。
    chunkSettings.size !== String(activeKb.config.child_chunk_size) ||  // 补全当前数据结构或表达式的这一项。
    chunkSettings.overlap !== String(activeKb.config.child_chunk_overlap) ||  // 补全当前数据结构或表达式的这一项。
    chunkSettings.embeddingModel !== activeKb.config.embedding_model  // 补全当前数据结构或表达式的这一项。
  ));  // 结束或衔接当前声明、表达式或组件参数。
  const uploadDisabled = !activeKb || uploadDocMutation.isPending;  // 计算或保存 uploadDisabled。

  // 保存后续文档确认可选的库默认分块设置。
  async function saveChunkSettings(event: FormEvent<HTMLFormElement>) {  // 声明 saveChunkSettings 的调用入口及其输入约定。
    event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
    if (!activeKb || !chunkSettings || !hasChunkChanges || updateConfigMutation.isPending) return;  // 仅在当前条件满足时执行后续逻辑。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      await updateConfigMutation.mutateAsync({  // 等待此异步操作完成再继续。
        kb_id: activeKb.kb_id,  // 记录知识库 ID。
        config: {  // 提供 config 的值或类型约束。
          ...activeKb.config,  // 展开已有属性，供当前对象或组件复用。
          chunk_strategy: chunkSettings.strategy,  // 记录切分时使用的策略。
          child_chunk_size: Number(chunkSettings.size),  // 记录子块最大长度。
          child_chunk_overlap: Number(chunkSettings.overlap),  // 记录相邻子块的重叠长度。
          embedding_model: chunkSettings.embeddingModel,  // 记录知识库索引向量模型。
        },  // 结束或衔接当前声明、表达式或组件参数。
      });  // 结束或衔接当前声明、表达式或组件参数。
      setChunkDraft(undefined);  // 执行 setChunkDraft，更新或消费当前数据。
    } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
      toast.error(err instanceof ApiError ? err.message : '保存入库设置失败');  // 执行 toast.error，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  // 按文件保存原件，单文件失败不影响其余文件继续上传。
  const onDrop = useCallback(  // 从 Hook 取得并跟踪 onDrop。
    async (acceptedFiles: File[]) => {  // 补全当前数据结构或表达式的这一项。
      if (!activeKb || uploadDisabled || acceptedFiles.length === 0) return;  // 仅在当前条件满足时执行后续逻辑。

      for (const file of acceptedFiles) {  // 补全当前数据结构或表达式的这一项。
        try {  // 执行可能失败的操作并进入相应清理或恢复分支。
          const doc = await uploadDocMutation.mutateAsync({  // 计算或保存 doc。
            kbId: activeKb.kb_id,  // 提供 kbId 的值或类型约束。
            file,  // 补全当前数据结构或表达式的这一项。
          });  // 结束或衔接当前声明、表达式或组件参数。
          toast.success(`「${doc.name}」已上传，待确认入库`);  // 执行 toast.success，更新或消费当前数据。
        } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
          const msg = err instanceof ApiError ? err.message : `「${file.name}」上传失败`;  // 计算或保存 msg。
          toast.error(msg);  // 执行 toast.error，更新或消费当前数据。
        }  // 结束或衔接当前声明、表达式或组件参数。
      }  // 结束或衔接当前声明、表达式或组件参数。
    },  // 结束或衔接当前声明、表达式或组件参数。
    [activeKb, uploadDisabled, uploadDocMutation],  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  const { getRootProps, getInputProps, isDragActive } = useDropzone({  // 补全当前数据结构或表达式的这一项。
    onDrop: (files) => void onDrop(files),  // 将 onDrop 交给此控件处理交互。
    disabled: uploadDisabled,  // 记录当前是否禁止交互。
    accept: {  // 提供 accept 的值或类型约束。
      'application/pdf': ['.pdf'],  // 使用这段固定文本、标签或类名。
      'text/markdown': ['.md', '.markdown'],  // 使用这段固定文本、标签或类名。
      'text/plain': ['.txt'],  // 使用这段固定文本、标签或类名。
      'application/msword': ['.doc'],  // 使用这段固定文本、标签或类名。
      'application/vnd.openxmlformats-officedocument.wordprocessingml.document': ['.docx'],  // 使用这段固定文本、标签或类名。
      'application/vnd.ms-powerpoint': ['.ppt'],  // 使用这段固定文本、标签或类名。
      'application/vnd.openxmlformats-officedocument.presentationml.presentation': ['.pptx'],  // 使用这段固定文本、标签或类名。
      'image/png': ['.png'],  // 使用这段固定文本、标签或类名。
      'image/jpeg': ['.jpg', '.jpeg'],  // 使用这段固定文本、标签或类名。
    },  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。

  async function handleCreateKb() {  // 声明 handleCreateKb 的调用入口及其输入约定。
    if (!newName.trim()) return;  // 仅在当前条件满足时执行后续逻辑。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      const created = await createKbMutation.mutateAsync({  // 计算或保存 created。
        name: newName.trim(),  // 提供 name 的值或类型约束。
        description: newDesc.trim(),  // 记录补充控件或业务信息的说明。
      });  // 结束或衔接当前声明、表达式或组件参数。
      setSelectedKbId(created.kb_id);  // 执行 setSelectedKbId，更新或消费当前数据。
      setNewName('');  // 执行 setNewName，更新或消费当前数据。
      setNewDesc('');  // 执行 setNewDesc，更新或消费当前数据。
      setCreateOpen(false);  // 执行 setCreateOpen，更新或消费当前数据。
      toast.success(`知识库「${created.name}」已创建`);  // 执行 toast.success，更新或消费当前数据。
    } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
      toast.error(err instanceof ApiError ? err.message : '创建知识库失败');  // 执行 toast.error，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  async function handleDeleteKb(kb: KnowledgeBaseItem) {  // 声明 handleDeleteKb 的调用入口及其输入约定。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      await deleteKbMutation.mutateAsync({ kb_id: kb.kb_id });  // 等待此异步操作完成再继续。
      onKnowledgeBaseDeleted(kb.kb_id);  // 执行 onKnowledgeBaseDeleted，更新或消费当前数据。
      if (selectedKbId === kb.kb_id) {  // 仅在当前条件满足时执行后续逻辑。
        setSelectedKbId('');  // 执行 setSelectedKbId，更新或消费当前数据。
      }  // 结束或衔接当前声明、表达式或组件参数。
      toast.info(`已删除知识库「${kb.name}」`);  // 执行 toast.info，更新或消费当前数据。
    } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
      toast.error(err instanceof ApiError ? err.message : '删除知识库失败');  // 执行 toast.error，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const latestConfigDraftRef = useRef<Record<string, KnowledgeBaseItem['config']>>({});
  const configQueueRef = useRef<Record<string, Promise<void>>>({});

  // 按知识库串行合并连续局部改动，避免第二次修改基于旧快照覆盖前一次提交。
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

  // 在指定的当前库上执行召回测试，展示服务端排序及匹配来源。
  async function handleRetrieveTest() {  // 声明 handleRetrieveTest 的调用入口及其输入约定。
    if (!activeKb || !retrieveQuery.trim()) return;  // 仅在当前条件满足时执行后续逻辑。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      await retrievePreviewMutation.mutateAsync({  // 等待此异步操作完成再继续。
        query: retrieveQuery.trim(),  // 提供 query 的值或类型约束。
        kb_ids: [activeKb.kb_id],  // 提供 kb_ids 的值或类型约束。
        top_k: activeKb.config.top_k,  // 提供 top_k 的值或类型约束。
      });  // 结束或衔接当前声明、表达式或组件参数。
    } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
      toast.error(err instanceof ApiError ? err.message : '召回测试失败');  // 执行 toast.error，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const roles = modelCatalog.data?.role_options ?? [];  // 计算或保存 roles。
  const labelForModel = (id: string) => modelCatalog.data?.model_labels?.[id] ?? '未命名模型';  // 计算或保存 labelForModel。
  const rerankRole = roles.find((item) => item.kind === 'rerank');
  const rerankModels = rerankRole?.models ?? [];
  const defaultReranker = rerankRole?.default_model && rerankModels.includes(rerankRole.default_model)
    ? rerankRole.default_model
    : rerankModels[0];
  const embeddingModels = roles.find((item) => item.kind === 'embedding')?.models ?? [];  // 计算或保存 embeddingModels。
  const rerankOptions = ensureCurrentOption(  // 计算或保存 rerankOptions。
    rerankModels.map((model) => ({ value: model, label: labelForModel(model) })), activeKb?.config.rerank_model,  // 执行 rerankModels.map，更新或消费当前数据。
    activeKb ? labelForModel(activeKb.config.rerank_model) : undefined,  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。
  const embeddingOptions = ensureCurrentOption(  // 计算或保存 embeddingOptions。
    embeddingModels.map((model) => ({ value: model, label: labelForModel(model) })), activeKb?.config.embedding_model,  // 执行 embeddingModels.map，更新或消费当前数据。
    activeKb ? labelForModel(activeKb.config.embedding_model) : undefined,  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <section className="flex h-full min-w-0 flex-1 overflow-hidden bg-[#f8fafc]">{/* 组织同一主题的界面区域。 */}
      {/* 左侧知识库集合列表 */}
      <div className="flex h-full w-72 shrink-0 flex-col border-r border-slate-200/85 bg-white">{/* 用容器组织本组内容和布局。 */}
        <div className="flex h-14 items-center justify-between border-b border-slate-100 px-4">{/* 用容器组织本组内容和布局。 */}
          <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
            <BookOpen className="h-4 w-4 text-blue-600" />{/* 渲染 BookOpen 组件或元素。 */}
            <h2 className="text-sm font-semibold tracking-tight text-slate-900">知识库集合</h2>{/* 渲染 h2 组件或元素。 */}
          </div>{/* 结束 div 对应的界面区域。 */}

          <DialogRoot open={createOpen} onOpenChange={setCreateOpen}>{/* 渲染 DialogRoot 组件或元素。 */}
            <DialogTrigger asChild>{/* 渲染 DialogTrigger 组件或元素。 */}
              <Button size="sm" className="h-7 rounded-lg px-2.5 text-xs">{/* 渲染 Button 组件或元素。 */}
                <Plus className="h-3.5 w-3.5" />{/* 渲染 Plus 组件或元素。 */}
                新建{/* 呈现当前控件的可见文本或子项。 */}
              </Button>{/* 结束 Button 对应的界面区域。 */}
            </DialogTrigger>{/* 结束 DialogTrigger 对应的界面区域。 */}
            <DialogContent /* 渲染 DialogContent 组件或元素。 */
              title="新建知识库" /* 设置用于标题或弹窗的简短名称。 */
              description="创建独立的领域文档空间，支持父子分块持久化（PostgreSQL + Milvus 3.0）。" /* 设置补充控件或业务信息的说明。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <div className="space-y-4">{/* 用容器组织本组内容和布局。 */}
                <div>{/* 用容器组织本组内容和布局。 */}
                  <label className="mb-1.5 block text-xs font-medium text-zinc-700">{/* 标注输入项并关联控件。 */}
                    知识库名称{/* 呈现当前控件的可见文本或子项。 */}
                  </label>{/* 结束 label 对应的界面区域。 */}
                  <Input /* 渲染 Input 组件或元素。 */
                    value={newName} /* 设置控件的当前值。 */
                    onChange={(e) => setNewName(e.target.value)} /* 设置输入值变化时更新上层状态。 */
                    placeholder="例如：后端开发规范手册" /* 提供 placeholder 的值或类型约束。 */
                    autoFocus /* 补全当前数据结构或表达式的这一项。 */
                  />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
                <div>{/* 用容器组织本组内容和布局。 */}
                  <label className="mb-1.5 block text-xs font-medium text-zinc-700">{/* 标注输入项并关联控件。 */}
                    用途说明（可选）{/* 呈现当前控件的可见文本或子项。 */}
                  </label>{/* 结束 label 对应的界面区域。 */}
                  <Input /* 渲染 Input 组件或元素。 */
                    value={newDesc} /* 设置控件的当前值。 */
                    onChange={(e) => setNewDesc(e.target.value)} /* 设置输入值变化时更新上层状态。 */
                    placeholder="简述包含的文档范围，辅助知识库助手检索" /* 提供 placeholder 的值或类型约束。 */
                  />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
                <div className="flex justify-end gap-2 pt-2">{/* 用容器组织本组内容和布局。 */}
                  <Button variant="outline" size="sm" onClick={() => setCreateOpen(false)}>{/* 渲染 Button 组件或元素。 */}
                    取消{/* 呈现当前控件的可见文本或子项。 */}
                  </Button>{/* 结束 Button 对应的界面区域。 */}
                  <Button /* 渲染 Button 组件或元素。 */
                    size="sm" /* 提供 size 的值或类型约束。 */
                    disabled={!newName.trim() || createKbMutation.isPending} /* 设置当前是否禁止交互。 */
                    onClick={() => void handleCreateKb()} /* 设置在用户点击时触发动作。 */
                  >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    {createKbMutation.isPending ? '创建中...' : '创建知识库'}{/* 将表达式计算的值放入当前界面区域。 */}
                  </Button>{/* 结束 Button 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
            </DialogContent>{/* 结束 DialogContent 对应的界面区域。 */}
          </DialogRoot>{/* 结束 DialogRoot 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        <div className="flex-1 space-y-1.5 overflow-y-auto p-3">{/* 用容器组织本组内容和布局。 */}
          {kbListQuery.isLoading && (  // 补全当前数据结构或表达式的这一项。
            <div className="space-y-2 p-1">{/* 用容器组织本组内容和布局。 */}
              {[1, 2].map((i) => (  // 补全当前数据结构或表达式的这一项。
                <div key={i} className="h-20 animate-pulse rounded-xl bg-zinc-100" />  // 用容器组织本组内容和布局。
              ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
            </div>  // 结束 div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

          {!kbListQuery.isLoading && knowledgeBases.length === 0 && (  // 补全当前数据结构或表达式的这一项。
            <div className="px-3 py-10 text-center text-xs text-zinc-400">{/* 用容器组织本组内容和布局。 */}
              暂无知识库，点击右上角「新建」{/* 呈现当前控件的可见文本或子项。 */}
            </div>  // 结束 div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

          {knowledgeBases.map((kb) => {  // 补全当前数据结构或表达式的这一项。
            const selected = activeKb?.kb_id === kb.kb_id;  // 计算或保存 selected。
            const docs = Array.isArray(kb.documents) ? kb.documents : [];  // 计算或保存 docs。
            const parentChunks = docs.reduce((acc, d) => acc + d.parent_chunks, 0);  // 计算或保存 parentChunks。
            const childChunks = docs.reduce((acc, d) => acc + d.child_chunks, 0);  // 计算或保存 childChunks。
            return (  // 返回当前状态下的组件内容。
              <div /* 用容器组织本组内容和布局。 */
                key={kb.kb_id} /* 设置保持列表项在刷新和排序后的身份。 */
                onClick={() => setSelectedKbId(kb.kb_id)} /* 设置在用户点击时触发动作。 */
                className={cn(  // 设置保持组件基础样式并合并局部样式。
                  'group relative rounded-xl border p-3 transition-all cursor-pointer',  // 使用这段固定文本、标签或类名。
                  selected  // 补全当前数据结构或表达式的这一项。
                    ? 'border-blue-300/80 bg-blue-50/55 shadow-[0_2px_8px_rgba(37,99,235,0.06)] ring-1 ring-blue-500/15'  // 补全当前数据结构或表达式的这一项。
                    : 'border-slate-200/75 bg-white hover:border-slate-300 hover:bg-slate-50/60',  // 补全当前数据结构或表达式的这一项。
                )} /* 结束或衔接当前声明、表达式或组件参数。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <div className="flex items-start justify-between gap-2">{/* 用容器组织本组内容和布局。 */}
                  <span className="truncate text-xs font-semibold text-zinc-900">{kb.name}</span>{/* 渲染行内文字或图标。 */}
                  <button /* 显示可操作按钮。 */
                    type="button" /* 设置声明控件语义或载荷类型。 */
                    title="删除知识库" /* 设置用于标题或弹窗的简短名称。 */
                    onClick={(e) => {  // 设置在用户点击时触发动作。
                      e.stopPropagation();  // 执行 e.stopPropagation，更新或消费当前数据。
                      setPendingDeleteKb(kb);  // 执行 setPendingDeleteKb，更新或消费当前数据。
                    }} /* 结束或衔接当前声明、表达式或组件参数。 */
                    className="rounded-md p-1 text-zinc-400 opacity-0 transition-all group-hover:opacity-100 hover:bg-red-50 hover:text-red-600 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                  >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    <Trash2 className="h-3 w-3" />{/* 渲染 Trash2 组件或元素。 */}
                  </button>{/* 结束 button 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
                <p className="mt-1 line-clamp-2 text-[11px] leading-relaxed text-zinc-500">{/* 呈现说明或提示文本。 */}
                  {kb.description || '未填写描述'}{/* 将表达式计算的值放入当前界面区域。 */}
                </p>{/* 结束 p 对应的界面区域。 */}
                <div className="mt-2.5 flex items-center gap-2 text-[10px] text-zinc-400">{/* 用容器组织本组内容和布局。 */}
                  <span>{docs.length} 篇文档</span>{/* 渲染行内文字或图标。 */}
                  <span>·</span>{/* 渲染行内文字或图标。 */}
                  <span>{kb.config.hybrid_bm25 ? 'Dense + BM25' : 'Dense'}</span>{/* 渲染行内文字或图标。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
                <div className="mt-2 flex items-center gap-3 border-t border-zinc-100 pt-2 text-[10px] text-zinc-400">{/* 用容器组织本组内容和布局。 */}
                  <span>{/* 渲染行内文字或图标。 */}
                    父章节块 <span className="font-semibold text-zinc-700">{parentChunks}</span>{/* 呈现当前控件的可见文本或子项。 */}
                  </span>{/* 结束 span 对应的界面区域。 */}
                  <span className="h-2.5 w-px bg-zinc-200" />{/* 渲染行内文字或图标。 */}
                  <span>{/* 渲染行内文字或图标。 */}
                    子向量块 <span className="font-semibold text-zinc-700">{childChunks}</span>{/* 呈现当前控件的可见文本或子项。 */}
                  </span>{/* 结束 span 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
              </div>  // 结束 div 对应的界面区域。
            );  // 结束或衔接当前声明、表达式或组件参数。
          })}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      {/* 右侧知识库详情、分块配置与召回测试 */}
      <div className="flex min-w-0 flex-1 flex-col overflow-y-auto">{/* 用容器组织本组内容和布局。 */}
        {!activeKb ? (  // 补全当前数据结构或表达式的这一项。
          <div className="flex flex-1 flex-col items-center justify-center p-8 text-center">{/* 用容器组织本组内容和布局。 */}
            <BookOpen className="mb-3 h-8 w-8 text-zinc-300" />{/* 渲染 BookOpen 组件或元素。 */}
            <p className="text-sm font-medium text-zinc-700">尚未创建或选择知识库</p>{/* 呈现说明或提示文本。 */}
            <p className="mt-1 text-xs text-zinc-400">点击左上角「新建」创建第一个持久化文档集合</p>{/* 呈现说明或提示文本。 */}
          </div>  // 结束 div 对应的界面区域。
        ) : (  // 补全当前数据结构或表达式的这一项。
          <div className="mx-auto w-full max-w-4xl px-7 py-6">{/* 用容器组织本组内容和布局。 */}
            <Tabs.Root /* 渲染 Tabs.Root 组件或元素。 */
              value={tab} /* 设置控件的当前值。 */
              onValueChange={(v) => setTab(v as 'documents' | 'settings' | 'retrieve')} /* 将 onValueChange 交给此控件处理交互。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Tabs.List className="mb-5 inline-flex gap-1 rounded-full bg-[#F1F5F9] p-1 text-xs font-medium">{/* 渲染 Tabs.List 组件或元素。 */}
                <Tabs.Trigger /* 渲染 Tabs.Trigger 组件或元素。 */
                  value="documents" /* 设置控件的当前值。 */
                  className="inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 text-[#475569] transition-all hover:text-[#0F172A] data-[state=active]:bg-white data-[state=active]:text-[#1D4ED8] data-[state=active]:shadow-sm" /* 记录保持组件基础样式并合并局部样式。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <Layers className="h-3.5 w-3.5" />{/* 渲染 Layers 组件或元素。 */}
                  <span>文档与切片 ({activeDocs.length})</span>{/* 渲染行内文字或图标。 */}
                </Tabs.Trigger>{/* 结束 Tabs.Trigger 对应的界面区域。 */}
                <Tabs.Trigger /* 渲染 Tabs.Trigger 组件或元素。 */
                  value="settings" /* 设置控件的当前值。 */
                  className="inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 text-[#475569] transition-all hover:text-[#0F172A] data-[state=active]:bg-white data-[state=active]:text-[#1D4ED8] data-[state=active]:shadow-sm" /* 记录保持组件基础样式并合并局部样式。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <Settings2 className="h-3.5 w-3.5" />{/* 渲染 Settings2 组件或元素。 */}
                  <span>检索策略</span>{/* 渲染行内文字或图标。 */}
                </Tabs.Trigger>{/* 结束 Tabs.Trigger 对应的界面区域。 */}
                <Tabs.Trigger /* 渲染 Tabs.Trigger 组件或元素。 */
                  value="retrieve" /* 设置控件的当前值。 */
                  className="inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 text-[#475569] transition-all hover:text-[#0F172A] data-[state=active]:bg-white data-[state=active]:text-[#1D4ED8] data-[state=active]:shadow-sm" /* 记录保持组件基础样式并合并局部样式。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <FlaskConical className="h-3.5 w-3.5" />{/* 渲染 FlaskConical 组件或元素。 */}
                  <span>召回测试</span>{/* 渲染行内文字或图标。 */}
                </Tabs.Trigger>{/* 结束 Tabs.Trigger 对应的界面区域。 */}
              </Tabs.List>{/* 结束 Tabs.List 对应的界面区域。 */}

              <Tabs.Content value="documents" className="space-y-4 outline-none">{/* 渲染 Tabs.Content 组件或元素。 */}
                {chunkSettings && (  // 补全当前数据结构或表达式的这一项。
                  <form onSubmit={(event) => void saveChunkSettings(event)}>{/* 建立用户输入和提交的表单。 */}
                    <fieldset /* 渲染 fieldset 组件或元素。 */
                      disabled={updateConfigMutation.isPending || uploadDocMutation.isPending} /* 设置当前是否禁止交互。 */
                      className="grid grid-cols-1 gap-5 rounded-2xl border border-zinc-200 bg-white p-5 sm:grid-cols-2" /* 记录保持组件基础样式并合并局部样式。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <div>{/* 用容器组织本组内容和布局。 */}
                        <div className="mb-1.5 text-xs font-medium text-zinc-700">文档切分模式</div>{/* 用容器组织本组内容和布局。 */}
                        <Select /* 渲染 Select 组件或元素。 */
                          value={chunkSettings.strategy} /* 设置控件的当前值。 */
                          onValueChange={(value) =>  // 将 onValueChange 交给此控件处理交互。
                            setChunkDraft({ ...chunkSettings, strategy: value as ChunkStrategy })  // 执行 setChunkDraft，更新或消费当前数据。
                          } /* 结束或衔接当前声明、表达式或组件参数。 */
                          options={CHUNK_STRATEGY_OPTIONS} /* 设置供用户选择的选项。 */
                        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                      <div>{/* 用容器组织本组内容和布局。 */}
                        <div className="mb-1.5 text-xs font-medium text-zinc-700">向量模型</div>{/* 用容器组织本组内容和布局。 */}
                        <Select /* 渲染 Select 组件或元素。 */
                          value={chunkSettings.embeddingModel} /* 设置控件的当前值。 */
                          disabled={hasSubmittedDocuments || !embeddingModels.length} /* 设置当前是否禁止交互。 */
                          options={embeddingOptions} /* 设置供用户选择的选项。 */
                          onValueChange={(value) => setChunkDraft({ ...chunkSettings, embeddingModel: value })} /* 将 onValueChange 交给此控件处理交互。 */
                        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        {hasSubmittedDocuments && (  // 补全当前数据结构或表达式的这一项。
                          <p className="mt-1.5 text-xs text-zinc-500">库中已有提交入库的文档，更换向量模型需重建索引。</p>  // 呈现说明或提示文本。
                        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                      <label className="text-xs font-medium text-zinc-700">{/* 标注输入项并关联控件。 */}
                        子块最大长度{/* 呈现当前控件的可见文本或子项。 */}
                        <Input /* 渲染 Input 组件或元素。 */
                          className="mt-1.5" /* 设置保持组件基础样式并合并局部样式。 */
                          type="number" /* 设置声明控件语义或载荷类型。 */
                          min={128} /* 提供 min 的值或类型约束。 */
                          max={2000} /* 提供 max 的值或类型约束。 */
                          required /* 补全当前数据结构或表达式的这一项。 */
                          value={chunkSettings.size} /* 设置控件的当前值。 */
                          onChange={(event) => setChunkDraft({ ...chunkSettings, size: event.target.value })} /* 记录输入值变化时更新上层状态。 */
                        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      </label>{/* 结束 label 对应的界面区域。 */}
                      <label className="text-xs font-medium text-zinc-700">{/* 标注输入项并关联控件。 */}
                        子块重叠长度{/* 呈现当前控件的可见文本或子项。 */}
                        <Input /* 渲染 Input 组件或元素。 */
                          className="mt-1.5" /* 设置保持组件基础样式并合并局部样式。 */
                          type="number" /* 设置声明控件语义或载荷类型。 */
                          min={0} /* 提供 min 的值或类型约束。 */
                          max={500} /* 提供 max 的值或类型约束。 */
                          required /* 补全当前数据结构或表达式的这一项。 */
                          value={chunkSettings.overlap} /* 设置控件的当前值。 */
                          onChange={(event) => setChunkDraft({ ...chunkSettings, overlap: event.target.value })} /* 记录输入值变化时更新上层状态。 */
                        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      </label>{/* 结束 label 对应的界面区域。 */}
                      <div className="flex items-center justify-between gap-3 sm:col-span-2">{/* 用容器组织本组内容和布局。 */}
                        <p className="text-xs text-zinc-500">确认入库时可使用这些默认设置。</p>{/* 呈现说明或提示文本。 */}
                        <Button type="submit" size="sm" disabled={!hasChunkChanges}>{/* 渲染 Button 组件或元素。 */}
                          {updateConfigMutation.isPending ? '保存中…' : '保存入库设置'}{/* 将表达式计算的值放入当前界面区域。 */}
                        </Button>{/* 结束 Button 对应的界面区域。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                    </fieldset>{/* 结束 fieldset 对应的界面区域。 */}
                  </form>  // 结束 form 对应的界面区域。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <div /* 用容器组织本组内容和布局。 */
                  {...getRootProps()} /* 补全当前数据结构或表达式的这一项。 */
                  className={cn(  // 设置保持组件基础样式并合并局部样式。
                    'flex flex-col items-center justify-center rounded-2xl border-2 border-dashed px-6 py-7 text-center transition-all cursor-pointer',  // 使用这段固定文本、标签或类名。
                    uploadDisabled && 'pointer-events-none opacity-65',  // 补全当前数据结构或表达式的这一项。
                    isDragActive  // 补全当前数据结构或表达式的这一项。
                      ? 'border-indigo-500 bg-indigo-50/60'  // 补全当前数据结构或表达式的这一项。
                      : 'border-zinc-200 bg-white hover:border-zinc-300 hover:bg-zinc-50/50',  // 补全当前数据结构或表达式的这一项。
                  )} /* 结束或衔接当前声明、表达式或组件参数。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <input {...getInputProps()} />{/* 渲染 input 组件或元素。 */}
                  <div className="mb-2.5 flex h-10 w-10 items-center justify-center rounded-xl bg-zinc-100 text-zinc-700">{/* 用容器组织本组内容和布局。 */}
                    {uploadDocMutation.isPending ? (  // 补全当前数据结构或表达式的这一项。
                      <Loader2 className="h-5 w-5 animate-spin text-indigo-600" />  // 渲染 Loader2 组件或元素。
                    ) : (  // 补全当前数据结构或表达式的这一项。
                      <UploadCloud className="h-5 w-5" />  // 渲染 UploadCloud 组件或元素。
                    )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                  <p className="text-xs font-medium text-zinc-800">{/* 呈现说明或提示文本。 */}
                    {uploadDocMutation.isPending  // 补全当前数据结构或表达式的这一项。
                      ? '正在上传原始文件…'  // 补全当前数据结构或表达式的这一项。
                      : isDragActive  // 补全当前数据结构或表达式的这一项。
                        ? '松开鼠标上传文件'  // 补全当前数据结构或表达式的这一项。
                        : '拖拽文件到此处，或点击选择本地文档'}{/* 呈现当前控件的可见文本或子项。 */}
                  </p>{/* 结束 p 对应的界面区域。 */}
                  <p className="mt-1 text-[11px] text-zinc-400">{/* 呈现说明或提示文本。 */}
                    支持 MD、TXT、PDF、Office 和图片。上传后可在文档列表中配置并确认入库。{/* 呈现当前控件的可见文本或子项。 */}
                  </p>{/* 结束 p 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}

                <KnowledgeDocumentList /* 渲染 KnowledgeDocumentList 组件或元素。 */
                  documents={activeDocs} /* 提供 documents 的值或类型约束。 */
                  updatedAt={activeKb.updated_at} /* 提供 updatedAt 的值或类型约束。 */
                  ingestDisabled={updateConfigMutation.isPending} /* 提供 ingestDisabled 的值或类型约束。 */
                  deleting={deleteDocMutation.isPending} /* 提供 deleting 的值或类型约束。 */
                  onIngest={setIngestDocId} /* 将 onIngest 交给此控件处理交互。 */
                  onDelete={setPendingDeleteDoc} /* 将 onDelete 交给此控件处理交互。 */
                />{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </Tabs.Content>{/* 结束 Tabs.Content 对应的界面区域。 */}

              <Tabs.Content value="settings" className="outline-none">{/* 渲染 Tabs.Content 组件或元素。 */}
                <div className="space-y-5 rounded-2xl border border-zinc-200/80 bg-white p-6 shadow-2xs">{/* 用容器组织本组内容和布局。 */}
                  <div className="flex items-center justify-between gap-4">{/* 用容器组织本组内容和布局。 */}
                    <div>{/* 用容器组织本组内容和布局。 */}
                      <div className="text-xs font-semibold text-zinc-900">多查询检索</div>{/* 用容器组织本组内容和布局。 */}
                      <p className="mt-0.5 text-[11px] text-zinc-500">{/* 呈现说明或提示文本。 */}
                        改写术语或拆分复合问题，和原问题一起检索。开启后会增加一次模型调用。{/* 呈现当前控件的可见文本或子项。 */}
                      </p>{/* 结束 p 对应的界面区域。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}
                    <Switch /* 渲染 Switch 组件或元素。 */
                      aria-label="多查询检索" /* 设置向辅助技术提供控件的可读名称。 */
                      checked={activeKb.config.query_strategy === 'multi_query'} /* 提供 checked 的值或类型约束。 */
                      disabled={updateConfigMutation.isPending} /* 设置当前是否禁止交互。 */
                      onCheckedChange={(checked) =>  // 将 onCheckedChange 交给此控件处理交互。
                        handlePatchConfig({ query_strategy: checked ? 'multi_query' : 'single' })  // 执行 handlePatchConfig，更新或消费当前数据。
                      } /* 结束或衔接当前声明、表达式或组件参数。 */
                    />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                  <div className="border-t border-zinc-100 pt-4">{/* 用容器组织本组内容和布局。 */}
                    <div className="flex items-center justify-between py-2">{/* 用容器组织本组内容和布局。 */}
                      <div>{/* 用容器组织本组内容和布局。 */}
                        <div className="text-xs font-semibold text-zinc-900">{/* 用容器组织本组内容和布局。 */}
                          开启 Milvus 稠密向量 + 中文 BM25 双路混合检索{/* 呈现当前控件的可见文本或子项。 */}
                        </div>{/* 结束 div 对应的界面区域。 */}
                        <div className="mt-0.5 text-[11px] text-zinc-500">{/* 用容器组织本组内容和布局。 */}
                          兼顾语义相似性与专业术语精确字面匹配（BM25BuiltInFunction chinese）{/* 呈现当前控件的可见文本或子项。 */}
                        </div>{/* 结束 div 对应的界面区域。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                      <Switch /* 渲染 Switch 组件或元素。 */
                        checked={activeKb.config.hybrid_bm25} /* 提供 checked 的值或类型约束。 */
                        onCheckedChange={(checked) => handlePatchConfig({ hybrid_bm25: checked })} /* 将 onCheckedChange 交给此控件处理交互。 */
                      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}

                    <div className="mt-3 flex items-center justify-between py-2">{/* 用容器组织本组内容和布局。 */}
                      <div>{/* 用容器组织本组内容和布局。 */}
                        <div className="text-xs font-semibold text-zinc-900">{/* 用容器组织本组内容和布局。 */}
                          开启 Cross-Encoder 精排重打分 (Rerank){/* 呈现当前控件的可见文本或子项。 */}
                        </div>{/* 结束 div 对应的界面区域。 */}
                        <div className="mt-0.5 text-[11px] text-zinc-500">{/* 用容器组织本组内容和布局。 */}
                          用原问题精排来自已启用文档的候选，返回前 {activeKb.config.top_k} 个父块。{/* 呈现当前控件的可见文本或子项。 */}
                        </div>{/* 结束 div 对应的界面区域。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                      <Switch /* 渲染 Switch 组件或元素。 */
                        checked={activeKb.config.rerank_enabled} /* 提供 checked 的值或类型约束。 */
                        disabled={updateConfigMutation.isPending || (!activeKb.config.rerank_enabled && !defaultReranker)}
                        onCheckedChange={(checked) => handlePatchConfig({
                          rerank_enabled: checked,
                          rerank_model: checked ? defaultReranker : '',
                        })}
                      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}

                    <div className="mt-3 grid grid-cols-1 gap-4 sm:grid-cols-2">{/* 用容器组织本组内容和布局。 */}
                      {activeKb.config.rerank_enabled && (  // 补全当前数据结构或表达式的这一项。
                        <div>{/* 用容器组织本组内容和布局。 */}
                          <label className="mb-1.5 block text-xs font-medium text-zinc-700">{/* 标注输入项并关联控件。 */}
                            Rerank 精排模型{/* 呈现当前控件的可见文本或子项。 */}
                          </label>{/* 结束 label 对应的界面区域。 */}
                          <Select /* 渲染 Select 组件或元素。 */
                            value={activeKb.config.rerank_model} /* 设置控件的当前值。 */
                            disabled={updateConfigMutation.isPending || !rerankModels.length} /* 设置当前是否禁止交互。 */
                            onValueChange={(val) => handlePatchConfig({ rerank_model: val })} /* 将 onValueChange 交给此控件处理交互。 */
                            options={rerankOptions} /* 设置供用户选择的选项。 */
                          />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        </div>  // 结束 div 对应的界面区域。
                      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <div>{/* 用容器组织本组内容和布局。 */}
                        <label className="mb-1.5 block text-xs font-medium text-zinc-700">{/* 标注输入项并关联控件。 */}
                          最终召回父块数 (Top-K){/* 呈现当前控件的可见文本或子项。 */}
                        </label>{/* 结束 label 对应的界面区域。 */}
                        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
                          <Input /* 渲染 Input 组件或元素。 */
                            type="number" /* 设置声明控件语义或载荷类型。 */
                            min={1} /* 提供 min 的值或类型约束。 */
                            max={20} /* 提供 max 的值或类型约束。 */
                            value={  // 设置控件的当前值。
                              topKDraft?.kbId === activeKb.kb_id  // 补全当前数据结构或表达式的这一项。
                                ? topKDraft.value  // 补全当前数据结构或表达式的这一项。
                                : String(activeKb.config.top_k)  // 补全当前数据结构或表达式的这一项。
                            } /* 结束或衔接当前声明、表达式或组件参数。 */
                            onChange={(e) =>  // 设置输入值变化时更新上层状态。
                              setTopKDraft({ kbId: activeKb.kb_id, value: e.target.value })  // 执行 setTopKDraft，更新或消费当前数据。
                            } /* 结束或衔接当前声明、表达式或组件参数。 */
                            onBlur={() => {  // 将 onBlur 交给此控件处理交互。
                              if (topKDraft?.kbId !== activeKb.kb_id) return;  // 仅在当前条件满足时执行后续逻辑。
                              const clamped = Math.min(20, Math.max(1, Number(topKDraft.value) || 4));  // 计算或保存 clamped。
                              setTopKDraft(undefined);  // 执行 setTopKDraft，更新或消费当前数据。
                              if (clamped !== activeKb.config.top_k) {  // 仅在当前条件满足时执行后续逻辑。
                                handlePatchConfig({ top_k: clamped });  // 执行 handlePatchConfig，更新或消费当前数据。
                              }  // 结束或衔接当前声明、表达式或组件参数。
                            }} /* 结束或衔接当前声明、表达式或组件参数。 */
                            onKeyDown={(e) => {  // 将 onKeyDown 交给此控件处理交互。
                              if (e.nativeEvent.isComposing) return;  // 仅在当前条件满足时执行后续逻辑。
                              if (e.key === 'Enter') {  // 仅在当前条件满足时执行后续逻辑。
                                e.currentTarget.blur();  // 执行 e.currentTarget.blur，更新或消费当前数据。
                              }  // 结束或衔接当前声明、表达式或组件参数。
                            }} /* 结束或衔接当前声明、表达式或组件参数。 */
                          />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        </div>{/* 结束 div 对应的界面区域。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
              </Tabs.Content>{/* 结束 Tabs.Content 对应的界面区域。 */}

              <Tabs.Content value="retrieve" className="space-y-4 outline-none">{/* 渲染 Tabs.Content 组件或元素。 */}
                <div className="rounded-2xl border border-zinc-200/80 bg-white p-5 shadow-2xs">{/* 用容器组织本组内容和布局。 */}
                  <div className="flex items-center gap-2.5">{/* 用容器组织本组内容和布局。 */}
                    <Input /* 渲染 Input 组件或元素。 */
                      value={retrieveQuery} /* 设置控件的当前值。 */
                      onChange={(e) => setRetrieveQuery(e.target.value)} /* 设置输入值变化时更新上层状态。 */
                      onKeyDown={(e) => {  // 将 onKeyDown 交给此控件处理交互。
                        if (e.nativeEvent.isComposing) return;  // 仅在当前条件满足时执行后续逻辑。
                        if (e.key === 'Enter') {  // 仅在当前条件满足时执行后续逻辑。
                          void handleRetrieveTest();  // 补全当前数据结构或表达式的这一项。
                        }  // 结束或衔接当前声明、表达式或组件参数。
                      }} /* 结束或衔接当前声明、表达式或组件参数。 */
                      placeholder="输入问题，按当前知识库策略检索" /* 提供 placeholder 的值或类型约束。 */
                      className="flex-1" /* 设置保持组件基础样式并合并局部样式。 */
                    />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    <Button /* 渲染 Button 组件或元素。 */
                      size="sm" /* 提供 size 的值或类型约束。 */
                      disabled={!retrieveQuery.trim() || retrievePreviewMutation.isPending} /* 设置当前是否禁止交互。 */
                      onClick={() => void handleRetrieveTest()} /* 设置在用户点击时触发动作。 */
                      className="h-9 px-4" /* 设置保持组件基础样式并合并局部样式。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      {retrievePreviewMutation.isPending ? (  // 补全当前数据结构或表达式的这一项。
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />  // 渲染 Loader2 组件或元素。
                      ) : (  // 补全当前数据结构或表达式的这一项。
                        <Search className="h-3.5 w-3.5" />  // 渲染 Search 组件或元素。
                      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <span>执行检索</span>{/* 渲染行内文字或图标。 */}
                    </Button>{/* 结束 Button 对应的界面区域。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}

                {retrievePreviewMutation.data && (  // 补全当前数据结构或表达式的这一项。
                  <div className="space-y-3">{/* 用容器组织本组内容和布局。 */}
                    {retrievePreviewMutation.data.length === 0 ? (  // 补全当前数据结构或表达式的这一项。
                      <div className="rounded-2xl border border-zinc-200/80 bg-white py-10 text-center text-xs text-zinc-400">{/* 用容器组织本组内容和布局。 */}
                        未在当前启用的文档中检索到匹配父块{/* 呈现当前控件的可见文本或子项。 */}
                      </div>  // 结束 div 对应的界面区域。
                    ) : (  // 补全当前数据结构或表达式的这一项。
                      retrievePreviewMutation.data.map((chunk, idx) => (  // 执行 retrievePreviewMutation.data.map，更新或消费当前数据。
                        <div /* 用容器组织本组内容和布局。 */
                          key={chunk.parent_id} /* 设置保持列表项在刷新和排序后的身份。 */
                          className="rounded-2xl border border-zinc-200/80 bg-white p-4 shadow-2xs" /* 设置保持组件基础样式并合并局部样式。 */
                        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">{/* 用容器组织本组内容和布局。 */}
                            <div className="flex items-center gap-2 text-xs">{/* 用容器组织本组内容和布局。 */}
                              <Badge tone="blue">#{idx + 1}</Badge>{/* 渲染 Badge 组件或元素。 */}
                              <span className="font-semibold text-zinc-900">{chunk.file_name}</span>{/* 渲染行内文字或图标。 */}
                              {(chunk.section_path ?? []).length > 0 && (  // 补全当前数据结构或表达式的这一项。
                                <span className="text-[11px] text-zinc-500">{/* 渲染行内文字或图标。 */}
                                  {(chunk.section_path ?? []).join(' > ')}{/* 将表达式计算的值放入当前界面区域。 */}
                                </span>  // 结束 span 对应的界面区域。
                              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                            </div>{/* 结束 div 对应的界面区域。 */}
                            <span className="rounded-md bg-emerald-50 px-2 py-0.5 font-mono text-[11px] font-medium text-emerald-700">{/* 渲染行内文字或图标。 */}
                              score: {chunk.score.toFixed(4)}{/* 提供 score 的值或类型约束。 */}
                            </span>{/* 结束 span 对应的界面区域。 */}
                          </div>{/* 结束 div 对应的界面区域。 */}
                          <p className="text-xs leading-relaxed whitespace-pre-wrap text-zinc-700">{/* 呈现说明或提示文本。 */}
                            {chunk.content}{/* 将表达式计算的值放入当前界面区域。 */}
                          </p>{/* 结束 p 对应的界面区域。 */}
                        </div>  // 结束 div 对应的界面区域。
                      ))  // 结束或衔接当前声明、表达式或组件参数。
                    )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>  // 结束 div 对应的界面区域。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </Tabs.Content>{/* 结束 Tabs.Content 对应的界面区域。 */}
            </Tabs.Root>{/* 结束 Tabs.Root 对应的界面区域。 */}
          </div>  // 结束 div 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      {activeKb && ingestDoc && (  // 补全当前数据结构或表达式的这一项。
        <DocumentIngestDialog /* 渲染 DocumentIngestDialog 组件或元素。 */
          key={ingestDoc.doc_id} /* 设置保持列表项在刷新和排序后的身份。 */
          document={ingestDoc} /* 提供 document 的值或类型约束。 */
          defaults={activeKb.config} /* 提供 defaults 的值或类型约束。 */
          embeddingModel={labelForModel(activeKb.config.embedding_model)} /* 提供 embeddingModel 的值或类型约束。 */
          onClose={() => setIngestDocId(undefined)} /* 将 onClose 交给此控件处理交互。 */
        />  // 结束或衔接当前声明、表达式或组件参数。
      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

      <DialogRoot /* 渲染 DialogRoot 组件或元素。 */
        open={pendingDeleteKb !== null} /* 提供 open 的值或类型约束。 */
        onOpenChange={(open) => {  // 设置同步弹出层的打开或关闭状态。
          if (!open) setPendingDeleteKb(null);  // 仅在当前条件满足时执行后续逻辑。
        }} /* 结束或衔接当前声明、表达式或组件参数。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <DialogContent /* 渲染 DialogContent 组件或元素。 */
          title="确认删除知识库" /* 设置用于标题或弹窗的简短名称。 */
          description={  // 设置补充控件或业务信息的说明。
            pendingDeleteKb  // 补全当前数据结构或表达式的这一项。
              ? `删除知识库「${pendingDeleteKb.name}」将永久清除其下全部文档、父章节块及向量索引，此操作不可撤销。`  // 补全当前数据结构或表达式的这一项。
              : undefined  // 补全当前数据结构或表达式的这一项。
          } /* 结束或衔接当前声明、表达式或组件参数。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <div className="flex justify-end gap-2 pt-2">{/* 用容器组织本组内容和布局。 */}
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteKb(null)}>{/* 渲染 Button 组件或元素。 */}
              取消{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
            <Button /* 渲染 Button 组件或元素。 */
              size="sm" /* 提供 size 的值或类型约束。 */
              disabled={deleteKbMutation.isPending} /* 设置当前是否禁止交互。 */
              className="bg-red-600 text-white hover:bg-red-700" /* 记录保持组件基础样式并合并局部样式。 */
              onClick={() => {  // 设置在用户点击时触发动作。
                if (!pendingDeleteKb) return;  // 仅在当前条件满足时执行后续逻辑。
                const target = pendingDeleteKb;  // 计算或保存配置代理实际连接的后端地址。
                setPendingDeleteKb(null);  // 执行 setPendingDeleteKb，更新或消费当前数据。
                void handleDeleteKb(target);  // 补全当前数据结构或表达式的这一项。
              }} /* 结束或衔接当前声明、表达式或组件参数。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              确认删除{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </DialogContent>{/* 结束 DialogContent 对应的界面区域。 */}
      </DialogRoot>{/* 结束 DialogRoot 对应的界面区域。 */}

      <DialogRoot /* 渲染 DialogRoot 组件或元素。 */
        open={pendingDeleteDoc !== null} /* 提供 open 的值或类型约束。 */
        onOpenChange={(open) => {  // 设置同步弹出层的打开或关闭状态。
          if (!open) setPendingDeleteDoc(null);  // 仅在当前条件满足时执行后续逻辑。
        }} /* 结束或衔接当前声明、表达式或组件参数。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <DialogContent /* 渲染 DialogContent 组件或元素。 */
          title="确认移除文档" /* 设置用于标题或弹窗的简短名称。 */
          description={  // 设置补充控件或业务信息的说明。
            pendingDeleteDoc  // 补全当前数据结构或表达式的这一项。
              ? pendingDeleteDoc.status === 'uploaded'  // 补全当前数据结构或表达式的这一项。
                ? `将删除已上传的原始文件「${pendingDeleteDoc.name}」。`  // 补全当前数据结构或表达式的这一项。
                : `移除文档「${pendingDeleteDoc.name}」将同步清理其父块与 Milvus 向量切片，是否继续？`  // 补全当前数据结构或表达式的这一项。
              : undefined  // 补全当前数据结构或表达式的这一项。
          } /* 结束或衔接当前声明、表达式或组件参数。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <div className="flex justify-end gap-2 pt-2">{/* 用容器组织本组内容和布局。 */}
            <Button variant="outline" size="sm" onClick={() => setPendingDeleteDoc(null)}>{/* 渲染 Button 组件或元素。 */}
              取消{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
            <Button /* 渲染 Button 组件或元素。 */
              size="sm" /* 提供 size 的值或类型约束。 */
              disabled={deleteDocMutation.isPending} /* 设置当前是否禁止交互。 */
              className="bg-red-600 text-white hover:bg-red-700" /* 记录保持组件基础样式并合并局部样式。 */
              onClick={() => {  // 设置在用户点击时触发动作。
                if (!pendingDeleteDoc) return;  // 仅在当前条件满足时执行后续逻辑。
                const target = pendingDeleteDoc;  // 计算或保存配置代理实际连接的后端地址。
                setPendingDeleteDoc(null);  // 执行 setPendingDeleteDoc，更新或消费当前数据。
                deleteDocMutation.mutate(  // 执行 deleteDocMutation.mutate，更新或消费当前数据。
                  { doc_id: target.doc_id },  // 补全当前数据结构或表达式的这一项。
                  {  // 结束或衔接当前声明、表达式或组件参数。
                    onSuccess: () => toast.info(`已删除文档「${target.name}」`),  // 记录在请求成功后更新界面或缓存。
                    onError: (err) =>  // 记录在失败时输出可恢复的提示。
                      toast.error(err instanceof ApiError ? err.message : '删除文档失败'),  // 执行 toast.error，更新或消费当前数据。
                  },  // 结束或衔接当前声明、表达式或组件参数。
                );  // 结束或衔接当前声明、表达式或组件参数。
              }} /* 结束或衔接当前声明、表达式或组件参数。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              确认移除{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </DialogContent>{/* 结束 DialogContent 对应的界面区域。 */}
      </DialogRoot>{/* 结束 DialogRoot 对应的界面区域。 */}
    </section>  // 结束 section 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
