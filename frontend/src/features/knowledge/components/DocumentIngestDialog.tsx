// 对比知识库默认配置与可选的模型建议，并按文档独立选择向量模型。点击确认才提交后台向量化。

import { useState, type FormEvent } from 'react';
import { Sparkles } from 'lucide-react';
import { toast } from 'sonner';
import type { ChunkingConfig, KnowledgeDocumentItem } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Select, type SelectOption } from '@/shared/components/ui/Select';
import { useIngestKnowledgeDocument, useRecommendDocumentChunking } from '../api';

function ChunkingSummary({ config }: { config: ChunkingConfig }) {
  const label = config.chunk_strategy === 'parent_child_markdown' ? '按章节做父子分块' : '固定窗口递归切分';
  return (
    <span className="mt-1 block text-xs leading-relaxed text-on-surface-variant">
      {label} · 子块 {config.child_chunk_size} 字符 · 重叠 {config.child_chunk_overlap} 字符
    </span>
  );
}

interface DocumentIngestDialogProps {
  document: KnowledgeDocumentItem;
  defaults: ChunkingConfig;
  defaultEmbeddingModel: string;
  embeddingOptions: SelectOption[];
  onClose: () => void;
}

export function DocumentIngestDialog({
  document,
  defaults,
  defaultEmbeddingModel,
  embeddingOptions,
  onClose,
}: DocumentIngestDialogProps) {
  const advisor = useRecommendDocumentChunking();
  const ingest = useIngestKnowledgeDocument();
  const [useRecommendation, setUseRecommendation] = useState(false);
  const [selectedEmbedding, setSelectedEmbedding] = useState(defaultEmbeddingModel);
  const suggestion = advisor.data;
  const effectiveEmbedding = embeddingOptions.some((opt) => opt.value === selectedEmbedding)
    ? selectedEmbedding
    : embeddingOptions[0]?.value ?? '';
  const canSubmit = !ingest.isPending && document.status === 'uploaded' && Boolean(effectiveEmbedding);

  function confirmIngestion(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!canSubmit || (useRecommendation && !suggestion)) return;
    ingest.mutate(
      {
        doc_id: document.doc_id,
        chunking: useRecommendation ? suggestion?.chunking : undefined,
        embedding_model: effectiveEmbedding || undefined,
      },
      {
        onSuccess: () => {
          toast.success(`「${document.name}」已提交入库`);
          onClose();
        },
      },
    );
  }

  return (
    <DialogRoot open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent title="确认文档入库" description={document.name} className="max-h-[90dvh] w-[calc(100%-2rem)] overflow-auto break-words">
        <form onSubmit={confirmIngestion} className="space-y-4">
          <fieldset disabled={ingest.isPending || document.status !== 'uploaded'} className="space-y-2">
            <legend className="mb-2 text-xs font-medium text-on-surface">分块策略</legend>
            <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-outline-variant bg-surface-container-low/60 p-3 text-sm text-on-surface">
              <input
                className="mt-0.5 accent-primary"
                type="radio"
                name="chunking"
                checked={!useRecommendation}
                onChange={() => setUseRecommendation(false)}
              />
              <span>
                <span className="font-medium">使用知识库默认</span>
                <ChunkingSummary config={defaults} />
              </span>
            </label>
            {suggestion ? (
              <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-outline-variant bg-surface-container-low/60 p-3 text-sm text-on-surface">
                <input
                  className="mt-0.5 accent-primary"
                  type="radio"
                  name="chunking"
                  checked={useRecommendation}
                  onChange={() => setUseRecommendation(true)}
                />
                <span>
                  <span className="font-medium">使用模型建议</span>
                  <ChunkingSummary config={suggestion.chunking} />
                  <span className="mt-2 block text-xs leading-relaxed text-on-surface-variant">{suggestion.reason}</span>
                </span>
              </label>
            ) : (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={advisor.isPending || ingest.isPending || document.status !== 'uploaded'}
                onClick={() => advisor.mutate({ doc_id: document.doc_id })}
              >
                <Sparkles className="h-3.5 w-3.5" />
                {advisor.isPending ? '正在生成建议…' : advisor.isError ? '重新生成建议' : '生成分块建议'}
              </Button>
            )}
            {advisor.isError && (
              <p role="status" className="text-xs leading-relaxed text-on-surface-variant">
                {getErrorMessage(advisor.error, '生成建议失败，可以继续使用默认配置')}
              </p>
            )}
          </fieldset>

          <div>
            <div className="mb-1.5 text-xs font-medium text-on-surface">本次入库向量模型</div>
            <Select
              ariaLabel="本次入库向量模型"
              value={effectiveEmbedding}
              disabled={ingest.isPending || document.status !== 'uploaded' || !embeddingOptions.length}
              placeholder={embeddingOptions.length ? '选择向量模型' : '请先在模型控制台添加向量模型'}
              options={embeddingOptions}
              onValueChange={setSelectedEmbedding}
            />
          </div>

          {ingest.isError && (
            <p role="alert" className="text-xs leading-relaxed text-error">
              {getErrorMessage(ingest.error, '提交入库失败，请重试')}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button type="button" size="sm" variant="outline" onClick={onClose}>稍后入库</Button>
            <Button type="submit" size="sm" disabled={!canSubmit}>
              {ingest.isPending ? '正在提交…' : document.status === 'uploaded' ? '开始入库' : '已提交入库'}
            </Button>
          </div>
        </form>
      </DialogContent>
    </DialogRoot>
  );
}
